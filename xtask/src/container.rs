//! The build container: an image from `tools/build.Dockerfile`, tagged by the
//! file's hash, with the host's cargo registry, the cargo-xwin download cache
//! and an sccache directory mounted so repeated builds reuse them.
//!
//! sccache caches compiled dependencies across checkouts: inside the container
//! every checkout is `/work`, so the same crate compiles to the same cache key
//! in any pool slot. It saves a checkout that has never built, or one after a
//! dependency bump, most of its compile time; a warm `target/` gains nothing.
//!
//! Only the Microsoft CRT and SDK cargo-xwin downloads are shared between
//! containers. Its cache root also holds a `clang-cl` link to the image's own
//! clang (and `lld-link`, `llvm-lib`, CMake toolchain files), and cargo-xwin
//! 0.23 fails with "File exists" on a link left dangling by an image whose
//! clang lives elsewhere. So the root is a tmpfs of each container's own, with
//! only the download mounted into it: lanes on different build images never
//! see each other's links.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";

/// The build image's name: the Dockerfile's hash, so a changed Dockerfile
/// builds a new image.
pub fn image_tag(root: &Path) -> Result<String> {
    let text = std::fs::read(root.join("tools/build.Dockerfile"))
        .context("read tools/build.Dockerfile")?;
    Ok(format!("ircord-gpui-build:{:016x}", fnv1a(&text)))
}

pub fn image(root: &Path) -> Result<String> {
    let dockerfile = root.join("tools/build.Dockerfile");
    let tag = image_tag(root)?;
    let present = Command::new("docker")
        .args(["image", "inspect", &tag])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("run docker")?
        .success();
    if !present {
        println!("building {tag} from tools/build.Dockerfile");
        let status = Command::new("docker")
            .args(["build", "-t", &tag, "-f"])
            .arg(&dockerfile)
            .arg(root.join("tools"))
            .status()?;
        if !status.success() {
            bail!("docker build of the build image failed");
        }
    }
    Ok(tag)
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME is set"))
}

/// `docker run` arguments shared by every container step.
pub fn base_args(root: &Path) -> Result<Vec<String>> {
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cargo"));
    let xwin_download = home().join(".cache/cargo-xwin").join("xwin");
    let sccache_dir = home().join(".cache/sccache");
    for dir in [
        cargo_home.join("registry"),
        cargo_home.join("git"),
        xwin_download.clone(),
        sccache_dir.clone(),
    ] {
        std::fs::create_dir_all(&dir)?;
    }
    let uid = output("id", &["-u"])?;
    let gid = output("id", &["-g"])?;
    let mut args: Vec<String> = vec![
        "run".into(),
        "--rm".into(),
        "--init".into(),
        "--user".into(),
        format!("{uid}:{gid}"),
        "-e".into(),
        "HOME=/tmp".into(),
        "-e".into(),
        "CARGO_HOME=/cargo-home".into(),
        "-e".into(),
        "CARGO_TERM_COLOR=always".into(),
        "-e".into(),
        "XWIN_ACCEPT_LICENSE=1".into(),
        "-v".into(),
        format!("{}:/work", root.display()),
        "-v".into(),
        format!(
            "{}:/cargo-home/registry",
            cargo_home.join("registry").display()
        ),
        "-v".into(),
        format!("{}:/cargo-home/git", cargo_home.join("git").display()),
        "-w".into(),
        "/work".into(),
    ];
    args.extend(xwin_cache_args(&xwin_download));
    // A CI runner starts with an empty cache and nothing restores one, so
    // there sccache would only write files nobody reads.
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        args.extend(sccache_args(&sccache_dir));
    }
    if let Ok(filter) = std::env::var("RUST_LOG") {
        args.push("-e".into());
        args.push(format!("RUST_LOG={filter}"));
    }
    Ok(args)
}

/// Where cargo-xwin keeps its cache in the container.
const XWIN_CACHE_DIR: &str = "/xwin-cache";

/// cargo-xwin's cache: a fresh tmpfs per container for the links it makes
/// to the image's tools, with the host's shared CRT/SDK download mounted at
/// its `xwin` subdirectory, the one place cargo-xwin looks for it.
fn xwin_cache_args(download: &Path) -> Vec<String> {
    vec![
        "-e".into(),
        format!("XWIN_CACHE_DIR={XWIN_CACHE_DIR}"),
        "--mount".into(),
        format!("type=tmpfs,destination={XWIN_CACHE_DIR},tmpfs-mode=1777"),
        "-v".into(),
        format!("{}:{XWIN_CACHE_DIR}/xwin", download.display()),
    ]
}

/// Where sccache keeps its cache in the container.
const SCCACHE_DIR: &str = "/sccache";

/// The most the shared sccache directory may hold. Each container runs its own
/// sccache server and counts the size alone, so with several containers
/// writing at once the directory can pass the cap a little before the next
/// one evicts.
const SCCACHE_SIZE: &str = "10G";

/// sccache as cargo's compiler wrapper, with the host's cache directory
/// mounted. It leaves incremental builds (the workspace crates in dev) alone
/// and caches the dependencies. Not used on GitHub Actions (see `base_args`).
fn sccache_args(dir: &Path) -> Vec<String> {
    vec![
        "-e".into(),
        format!("SCCACHE_DIR={SCCACHE_DIR}"),
        "-e".into(),
        format!("SCCACHE_CACHE_SIZE={SCCACHE_SIZE}"),
        "-e".into(),
        "RUSTC_WRAPPER=sccache".into(),
        "-v".into(),
        format!("{}:{SCCACHE_DIR}", dir.display()),
    ]
}

/// Run `cmd` in the build container with the repository at `/work`.
pub fn run(root: &Path, cmd: &[&str]) -> Result<()> {
    run_with(root, &[], cmd)
}

pub fn run_with(root: &Path, extra: &[String], cmd: &[&str]) -> Result<()> {
    let image = image(root)?;
    let mut args = base_args(root)?;
    args.extend(extra.iter().cloned());
    args.push(image);
    args.extend(cmd.iter().map(|s| s.to_string()));
    let status = Command::new("docker").args(&args).status()?;
    if !status.success() {
        // Show the command up to an inline script, not the script itself.
        let end = cmd
            .iter()
            .position(|a| *a == "-c")
            .map_or(cmd.len(), |i| i + 1);
        let shown = cmd[..end].join(" ");
        bail!("`{shown}` failed in the build container");
    }
    Ok(())
}

/// `IRCORD_UPDATES=1` for the app's release build when the host sets it (only
/// the publish workflow does): those copies check for and install updates.
/// Only the builds get it, never clippy or the tests.
fn updates_args(host: Option<&str>) -> Vec<String> {
    match host {
        Some("1") => vec!["-e".into(), "IRCORD_UPDATES=1".into()],
        _ => Vec::new(),
    }
}

fn host_updates() -> Vec<String> {
    updates_args(std::env::var("IRCORD_UPDATES").ok().as_deref())
}

pub fn build_windows(root: &Path) -> Result<()> {
    run_with(
        root,
        &host_updates(),
        &[
            "cargo",
            "xwin",
            "build",
            "--release",
            "--target",
            WINDOWS_TARGET,
            "--package",
            "ircord-app",
            "--bin",
            "ircord",
        ],
    )?;
    let exe = root.join(format!("target/{WINDOWS_TARGET}/release/ircord.exe"));
    copy_to_dist(root, &exe, "ircord.exe")
}

pub fn build_linux(root: &Path) -> Result<()> {
    build_linux_with(root, &[])?;
    package_linux(root)
}

/// [`build_linux`] with Cargo features of the app turned on, such as
/// `ircord-app/web-engine`.
pub fn build_linux_with(root: &Path, features: &[&str]) -> Result<()> {
    let joined = features.join(",");
    let mut cmd = vec![
        "cargo",
        "build",
        "--release",
        "--package",
        "ircord-app",
        "--bin",
        "ircord",
        "--package",
        "ircord-video-gst",
        "--bin",
        "ircord-video",
    ];
    if !features.is_empty() {
        cmd.extend(["--features", &joined]);
    }
    run_with(root, &host_updates(), &cmd)?;
    copy_to_dist(root, &root.join("target/release/ircord"), "ircord")?;
    copy_to_dist(
        root,
        &root.join("target/release/ircord-video"),
        "ircord-video",
    )
}

/// `dist/ircord-linux-x86_64.tar.gz`: the binary, the `ircord-video` helper,
/// a desktop entry, the icon and `install.sh`, which installs them for the
/// current user.
fn package_linux(root: &Path) -> Result<()> {
    let stage = root.join("target/package/ircord");
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;
    let linux = root.join("packaging/linux");
    for (from, to) in [
        (root.join("dist/ircord"), "ircord"),
        (root.join("dist/ircord-video"), "ircord-video"),
        (
            linux.join("com.ircord.gpui.desktop"),
            "com.ircord.gpui.desktop",
        ),
        (linux.join("ircord.svg"), "ircord.svg"),
        (linux.join("ircord.png"), "ircord.png"),
        (linux.join("install.sh"), "install.sh"),
    ] {
        std::fs::copy(&from, stage.join(to)).with_context(|| format!("copy {}", from.display()))?;
    }
    let tarball = root.join("dist/ircord-linux-x86_64.tar.gz");
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&tarball)
        .arg("-C")
        .arg(root.join("target/package"))
        .args(["--owner=0", "--group=0", "ircord"])
        .status()
        .context("run tar")?;
    if !status.success() {
        bail!("tar failed");
    }
    let size = std::fs::metadata(&tarball)?.len();
    println!("built {} ({:.1} MB)", tarball.display(), size as f64 / 1e6);
    Ok(())
}

pub fn copy_to_dist(root: &Path, built: &Path, name: &str) -> Result<()> {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist)?;
    let to = dist.join(name);
    std::fs::copy(built, &to).with_context(|| format!("copy {}", built.display()))?;
    let size = std::fs::metadata(&to)?.len();
    println!("built {} ({:.1} MB)", to.display(), size as f64 / 1e6);
    Ok(())
}

fn output(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd).args(args).output()?;
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_updates_set_to_1_reach_the_build() {
        assert_eq!(updates_args(Some("1")), ["-e", "IRCORD_UPDATES=1"]);
        for host in [None, Some(""), Some("0"), Some("yes")] {
            assert!(updates_args(host).is_empty(), "{host:?}");
        }
    }

    #[test]
    fn the_shared_arguments_never_carry_updates() {
        let root = std::env::temp_dir();
        let args = base_args(&root).unwrap();
        assert!(!args.iter().any(|a| a.contains("IRCORD_UPDATES")));
    }

    /// No host directory is mounted at the cache root, where cargo-xwin puts
    /// its `clang-cl` link: only the download below it is shared.
    #[test]
    fn xwin_links_stay_in_the_container() {
        let args = xwin_cache_args(Path::new("/home/me/.cache/cargo-xwin/xwin"));
        assert!(args.contains(&format!("XWIN_CACHE_DIR={XWIN_CACHE_DIR}")));
        assert!(args.contains(&format!(
            "type=tmpfs,destination={XWIN_CACHE_DIR},tmpfs-mode=1777"
        )));
        let binds: Vec<&String> = args
            .iter()
            .zip(args.iter().skip(1))
            .filter(|(flag, _)| *flag == "-v")
            .map(|(_, bind)| bind)
            .collect();
        assert_eq!(
            binds,
            [&format!(
                "/home/me/.cache/cargo-xwin/xwin:{XWIN_CACHE_DIR}/xwin"
            )]
        );
    }
}
