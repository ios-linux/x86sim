//! xtool (built from source) and the Darwin SDK: built by xtool from Xcode.xip (or an extracted Xcode.app), kept in
//! ~/.cache/xtool as a portable darwin.xtoolsdk and registered with SwiftPM; then completed for Swift Build (the SDK
//! tools in every platform's Developer/usr/bin, input encodings, cross-import overlays, no text-based stubs) and given
//! OpenAppleMacros (SwiftData, widget #Preview, #Predicate) as its macro plugin server.
//!
//! xtool stamps every SDK it builds (darwin-sdk-version.txt) and `xtool dev` refuses an SDK with another stamp. The
//! portable SDK registers "slim", which cannot be updated in place: after the xtool pin moves, only a rebuild from
//! Xcode.xip fixes a registered SDK.
use super::super::{assets, home, pins, sdk_bundle, stream, tools};
use super::{tc_command, Say};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The stamp inside an SDK bundle ("" when it has none, an SDK from before the stamp)
pub fn stamp(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("darwin-sdk-version.txt")).map(|s| s.trim_end_matches(['\r', '\n']).to_string()).unwrap_or_default()
}

/// Whether DIR carries the stamp the pinned xtool writes
pub fn current(dir: &Path, expected: &str) -> bool {
    stamp(dir) == expected
}

pub fn stale_note(has: &str, expected: &str) -> String {
    format!(
        "The Darwin SDK was built by an older xtool (stamp '{}'; the pinned xtool needs '{expected}'). xtool dev would stop with 'Darwin SDK is out of date, and was installed in slim mode'. A slim SDK cannot be updated in place, so it is rebuilt from Xcode.xip.",
        if has.is_empty() { "none" } else { has }
    )
}

pub fn cache_dir() -> PathBuf {
    home().join(".cache/xtool")
}

/// The newest (by time) entry of the SDK cache named darwin-*SUFFIX
fn newest_cached(suffix: &str) -> Option<PathBuf> {
    crate::dev::ship::glob_dir(&cache_dir(), "darwin-", suffix).into_iter().filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p))).max().map(|x| x.1)
}

/// Xcode's SiriSSUKitModel resources (App Shortcuts training): $SSU_RESOURCES, else as kept beside the newest SDK cache
pub fn ssu_resources() -> Option<PathBuf> {
    std::env::var_os("SSU_RESOURCES").filter(|s| !s.is_empty()).map(PathBuf::from).or_else(|| newest_cached(".xtoolsdk.SiriSSUKitModel"))
}

/// Where the SiriSSUKitModel resources of the newest SDK cache go
pub fn ssu_dir() -> Option<PathBuf> {
    newest_cached(".xtoolsdk").map(|p| PathBuf::from(format!("{}.SiriSSUKitModel", p.display())))
}

/// An extracted Xcode.app to build the SDK from when no .xip is given (~/xcode-apple-sdk-src/Xcode.app)
pub fn source_app() -> Option<PathBuf> {
    Some(home().join("xcode-apple-sdk-src/Xcode.app")).filter(|p| p.is_dir())
}

/// What builds the SDK
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Xip(PathBuf),
    App(PathBuf),
}

/// What setup does about the SDK
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// registered and current
    Keep,
    Build(Source),
    /// a cached bundle with the right stamp (repair)
    Register(PathBuf),
    /// nothing to build from
    NoSource,
}

fn from_path(p: &Path) -> Option<Source> {
    if p.is_file() {
        Some(Source::Xip(p.into()))
    } else if p.is_dir() {
        Some(Source::App(p.into()))
    } else {
        None
    }
}

fn source(xip: Option<&Path>, app: Option<&Path>) -> Option<Source> {
    xip.and_then(from_path).or_else(|| app.filter(|a| a.is_dir()).map(|a| Source::App(a.into())))
}

/// Setup's SDK step: a registered SDK with the pinned stamp stays; else it is built (a stale one with a note)
pub fn plan(registered: bool, bundle: &Path, expected: &str, xip: Option<&Path>, app: Option<&Path>) -> (Option<String>, Plan) {
    let note = (registered && !current(bundle, expected)).then(|| stale_note(&stamp(bundle), expected));
    if registered && note.is_none() {
        return (None, Plan::Keep);
    }
    (note, source(xip, app).map_or(Plan::NoSource, Plan::Build))
}

/// Repair (after a toolchain swap): the newest cached bundle with the pinned stamp is registered again; else one is
/// built (a stale cached one is never registered: `xtool dev` would refuse it)
pub fn repair_plan(cache: &Path, expected: &str, xip: Option<&Path>, app: Option<&Path>) -> (Option<String>, Plan) {
    let cached = cached_bundles(cache);
    if let Some(c) = cached.iter().find(|c| current(c, expected)) {
        return (None, Plan::Register(c.clone()));
    }
    let note = cached.first().map(|c| format!("{} Not re-registering the cached bundle {}", stale_note(&stamp(c), expected), c.display()));
    (note, source(xip, app).map_or(Plan::NoSource, Plan::Build))
}

/// The cached darwin-*.xtoolsdk bundles in CACHE, newest first
fn cached_bundles(cache: &Path) -> Vec<PathBuf> {
    let mut cached: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(cache)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("darwin-") && e.file_name().to_string_lossy().ends_with(".xtoolsdk"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    cached.sort_by_key(|c| std::cmp::Reverse(c.0));
    cached.into_iter().map(|c| c.1).collect()
}

/// Shallow-fetches one commit into a cache dir (kept: the next build reuses it)
pub fn fetch_commit(repo: &str, sha: &str, dir: &Path) -> Result<()> {
    if dir.join(".git").is_dir() {
        return Ok(());
    }
    let git = |args: &[&str]| -> Result<()> {
        let s = Command::new("git").arg("-C").arg(dir).args(args).stdin(Stdio::null()).status()?;
        anyhow::ensure!(s.success(), "git {} failed in {}", args.join(" "), dir.display());
        Ok(())
    };
    std::fs::create_dir_all(dir)?;
    git(&["init", "-q"])?;
    git(&["fetch", "-q", "--depth", "1", repo, sha])?;
    git(&["checkout", "-q", "FETCH_HEAD"])
}

/// SwiftPM's own build system for host builds: Swift Build (the default from Swift 6.4) first identifies the linker by
/// running /usr/sbin/ld -version_details and stops on GNU ld versions it can't parse, as binutils 2.47's
/// "GNU ld version 2.47.20260726" (Fedora, #271). Passed to --show-bin-path too, whose path depends on it.
pub const NATIVE: [&str; 2] = ["--build-system", "native"];

/// `swift build ARGS` in DIR (SwiftPM's native build system) with the toolchain first on PATH, stdout dropped (its
/// errors stay on stderr)
fn swift_build(dir: &Path, args: &[&str], say: Say) -> Result<()> {
    let mut c = tc_command("swift");
    c.arg("build").args(NATIVE).args(args).current_dir(dir);
    let mut out = vec![];
    let rc = stream(c, &mut |l| out.push(l.to_string()))?;
    if rc != 0 {
        for l in out.iter().rev().take(40).rev() {
            say(l);
        }
        bail!("swift build failed in {}", dir.display());
    }
    Ok(())
}

/// The Swift toolchain's root (its usr/bin/swift's parent's parent). The swift on PATH can be a proxy that lives
/// outside the toolchain: swiftly's ~/.local/share/swiftly/bin/swift is a link to the swiftly binary, which runs the
/// selected toolchain's swift. Then the compiler names its own toolchain: -print-target-info's runtimeResourcePath
/// is <root>/usr/lib/swift.
pub fn toolchain_root() -> Result<PathBuf> {
    root_of(&super::super::which("swift").context("no swift on PATH")?)
}

/// The root of the toolchain the driver S (swift or swiftc) runs. The answer does not depend on the current folder:
/// swiftly picks a toolchain from a .swift-version in it or above, so the compiler is asked from /, which gives its
/// default (the toolchain setup patched and registered the SDK with), for setup and for `x86sim pod` in a project alike
pub(super) fn root_of(s: &Path) -> Result<PathBuf> {
    let up3 = |p: &Path| p.parent().and_then(Path::parent).and_then(Path::parent).map(Path::to_path_buf);
    let root = up3(&std::fs::canonicalize(s)?).context("swift's toolchain")?;
    if root.join("usr/bin/swift-frontend").is_file() {
        return Ok(root);
    }
    // the link's own path, not its target: swiftly acts as the tool its argv[0] names
    let o = super::super::command(std::path::absolute(s)?).arg("-print-target-info").current_dir("/").stdin(Stdio::null()).output().with_context(|| format!("{} -print-target-info", s.display()))?;
    anyhow::ensure!(o.status.success(), "{} -print-target-info failed: {}", s.display(), String::from_utf8_lossy(&o.stderr).trim());
    let info: serde_json::Value = serde_json::from_slice(&o.stdout).with_context(|| format!("{} -print-target-info", s.display()))?;
    let res = info["paths"]["runtimeResourcePath"].as_str().with_context(|| format!("{} -print-target-info names no runtimeResourcePath", s.display()))?;
    let root = up3(&std::fs::canonicalize(res)?).context("swift's toolchain")?;
    anyhow::ensure!(root.join("usr/bin/swift-frontend").is_file(), "no usr/bin/swift-frontend in {}, the toolchain {} runs", root.display(), s.display());
    Ok(root)
}

/// xtool at the pinned commit, with the Swift runtime libraries next to it ($ORIGIN only); ~/.local/bin/xtool links to it
pub fn install_xtool(say: Say) -> Result<()> {
    let p = pins::get("xtool");
    let src = home().join(".cache/omarchy-apple-dev").join(format!("xtool-{}", p.commit));
    let dest = home().join(".local/lib/omarchy-apple-dev").join(format!("xtool-{}", p.commit));
    // the runtime libraries are copied after xtool: checking libswiftCore.so too finishes a run that stopped there
    if !dest.join("xtool").is_file() || !dest.join("libswiftCore.so").exists() {
        fetch_commit(&p.repo, &p.commit, &src)?;
        say(&format!("Building xtool {} (first run: about 7 minutes)", p.commit));
        swift_build(&src, &["-c", "release", "--product", "xtool", "-Xswiftc", "-no-toolchain-stdlib-rpath"], say)?;
        let o = tc_command("swift").args(["build", "-c", "release", "--show-bin-path"]).args(NATIVE).current_dir(&src).output()?;
        let bin = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        let runtime = toolchain_root()?.join("usr/lib/swift/linux");
        std::fs::create_dir_all(&dest)?;
        install(&bin.join("xtool"), &dest.join("xtool"), 0o755)?;
        let ldd = Command::new("ldd").arg(dest.join("xtool")).env("LD_LIBRARY_PATH", &runtime).output()?;
        for l in String::from_utf8_lossy(&ldd.stdout).lines() {
            // "libX.so => /path (0x...)"
            if let Some(lib) = l.split_whitespace().nth(2).map(PathBuf::from).filter(|p| p.starts_with(&runtime)) {
                install(&lib, &dest.join(lib.file_name().unwrap()), 0o644)?;
            }
        }
    }
    link(&dest.join("xtool"), &home().join(".local/bin/xtool"))
}

/// cp + chmod (as install -m)
pub fn install(from: &Path, to: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = to.with_file_name(format!(".{}.tmp", to.file_name().unwrap().to_string_lossy()));
    std::fs::copy(from, &tmp).with_context(|| format!("copying {}", from.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
    std::fs::rename(&tmp, to)?;
    Ok(())
}

/// A symlink at `at` (replacing what is there)
pub fn link(target: &Path, at: &Path) -> Result<()> {
    std::fs::create_dir_all(at.parent().unwrap())?;
    let _ = std::fs::remove_file(at);
    std::os::unix::fs::symlink(target, at).with_context(|| format!("linking {}", at.display()))
}

fn xtool() -> PathBuf {
    home().join(".local/bin/xtool")
}

/// Whether SwiftPM lists the darwin SDK (an exact line: a broken bundle's warning also contains "darwin")
pub fn registered() -> bool {
    tc_command("swift").args(["sdk", "list"]).stderr(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l == "darwin"))
}

/// Registers the SDK bundle at DIR into the toolchain first on PATH (swift sdk install refuses to overwrite: cleared first)
pub fn register(dir: &Path, say: Say) -> Result<()> {
    let _ = tc_command("swift").args(["sdk", "remove", "darwin"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let mut c = tc_command(xtool());
    c.args(["sdk", "install"]).arg(dir);
    anyhow::ensure!(stream(c, say)? == 0, "xtool sdk install {} failed", dir.display());
    Ok(())
}

/// macOS tar without COPYFILE_DISABLE=1 adds an AppleDouble ._NAME file beside every file with extended attributes;
/// in an Xcode.app tree copied that way they end up in the SDK (a ._iPhoneOS.sdk next to iPhoneOS.sdk). Deletes only
/// regular files named ._* that carry the AppleDouble magic (00 05 16 07); the count removed
pub fn remove_appledouble(root: &Path) -> Result<usize> {
    const MAGIC: [u8; 4] = [0x00, 0x05, 0x16, 0x07];
    let hint = "Make the tree readable and writable, or copy it again with COPYFILE_DISABLE=1.";
    let mut n = 0;
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let rd = std::fs::read_dir(&dir).with_context(|| format!("{}: {hint}", dir.display()))?;
        for e in rd {
            let e = e.with_context(|| format!("{}: {hint}", dir.display()))?;
            let (p, t) = (e.path(), e.file_type()?);
            if t.is_dir() {
                todo.push(p);
            } else if t.is_file() && e.file_name().as_encoded_bytes().starts_with(b"._") {
                let mut magic = [0u8; 4];
                let full = std::fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic)).is_ok();
                if full && magic == MAGIC {
                    std::fs::remove_file(&p).with_context(|| format!("{}: {hint}", p.display()))?;
                    n += 1;
                }
            }
        }
    }
    Ok(n)
}

/// Builds the portable darwin.xtoolsdk from an Xcode.xip or Xcode.app, keeps it in the cache (it survives toolchain
/// swaps and re-registers with no .xip and no network) and registers it
pub fn build_and_register(src: &Source, say: Say) -> Result<PathBuf> {
    let (Source::Xip(from) | Source::App(from)) = src;
    if let Source::App(app) = src {
        let n = remove_appledouble(app)?;
        if n > 0 {
            say(&format!("Removed {n} AppleDouble ._ files from {} (copy with COPYFILE_DISABLE=1 next time)", app.display()));
        }
    }
    let cache = cache_dir();
    std::fs::create_dir_all(&cache)?;
    let tmp = super::pods::tempdir(&cache, ".build")?;
    let mut c = tc_command(xtool());
    c.args(["sdk", "build"]).arg(from).arg(&tmp.0);
    anyhow::ensure!(stream(c, say)? == 0, "xtool sdk build failed");
    // named after the iOS SDK inside it
    let sdks = tmp.0.join("darwin.xtoolsdk/Developer/Platforms/iPhoneOS.platform/Developer/SDKs");
    let mut names: Vec<String> = std::fs::read_dir(&sdks)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("iPhoneOS") && n[8..].starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(".sdk"))
        .collect();
    names.sort();
    let ver = names.last().map(|n| n.trim_end_matches(".sdk").to_string()).unwrap_or_else(|| "unknown".into());
    let cached = cache.join(format!("darwin-{ver}.xtoolsdk"));
    let _ = std::fs::remove_dir_all(&cached);
    std::fs::rename(tmp.0.join("darwin.xtoolsdk"), &cached)?;
    say(&format!("SDK cache kept at: {}", cached.display()));
    // ship builds stamp DTXcode / DTXcodeBuild from Xcode's version.plist and train App Shortcuts with its phrase lists
    let side = |ext: &str| PathBuf::from(format!("{}.{ext}", cached.display()));
    let _ = std::fs::remove_dir_all(side("SiriSSUKitModel"));
    match src {
        Source::App(app) => {
            if app.join("Contents/version.plist").is_file() {
                std::fs::copy(app.join("Contents/version.plist"), side("version.plist"))?;
            }
            let ssu = app.join("Contents/Frameworks/SiriSSUKitModel.framework/Versions/A/Resources");
            if ssu.is_dir() {
                super::pods::sh(Command::new("cp").arg("-R").arg(&ssu).arg(side("SiriSSUKitModel")))?;
            }
        }
        Source::Xip(x) => {
            match crate::xip::version_plist(x) {
                Ok((b, v)) => {
                    std::fs::write(side("version.plist"), b)?;
                    say(&format!("Xcode version recorded: {v}"));
                }
                Err(e) => say(&format!("could not read Xcode's version from the .xip ({e:#}); ship builds will ask for XCODE_VERSION and XCODE_BUILD")),
            }
            if let Err(e) = crate::xip::siri_ssu(x, &side("SiriSSUKitModel")) {
                let _ = std::fs::remove_dir_all(side("SiriSSUKitModel"));
                say(&format!("could not read Xcode's SiriSSUKitModel resources from the .xip ({e:#}); ship builds with App Shortcuts need SSU_RESOURCES"));
            }
        }
    }
    // the platforms' stub executables Swift Build copies into products (iMessage sticker / app extensions'
    // MessagesApplicationExtensionStub); xtool's SDK has no Library/Application Support
    match crate::xip::platform_support(from, &cached) {
        Ok(n) => say(&format!("Xcode's platform stubs: {n} files")),
        Err(e) => say(&format!("could not read the platforms' Library/Application Support from {} ({e:#}); Messages extensions will not build", from.display())),
    }
    register(&cached, say)?;
    Ok(cached)
}

fn read_plist(p: &Path) -> Result<plist::Dictionary> {
    plist::from_file(p).with_context(|| format!("reading {}", p.display()))
}

fn write_plist(p: &Path, d: &plist::Dictionary, binary: bool) -> Result<()> {
    let tmp = PathBuf::from(format!("{}.tmp", p.display()));
    if binary {
        plist::to_file_binary(&tmp, d)?;
    } else {
        plist::to_file_xml(&tmp, d)?;
    }
    std::fs::rename(&tmp, p)?;
    Ok(())
}

fn dict<'a>(d: &'a mut plist::Dictionary, k: &str) -> &'a mut plist::Dictionary {
    if !d.get(k).is_some_and(|v| v.as_dictionary().is_some()) {
        d.insert(k.into(), plist::Dictionary::new().into());
    }
    d.get_mut(k).and_then(|v| v.as_dictionary_mut()).unwrap()
}

/// The SDK dirs of every platform (not the version-less links)
fn sdk_dirs(bundle: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for p in tools::PLATFORMS {
        let sdks = bundle.join(format!("Developer/Platforms/{p}.platform/Developer/SDKs"));
        let mut d: Vec<PathBuf> = std::fs::read_dir(&sdks).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
        d.sort();
        v.extend(d);
    }
    v
}

/// Every SDK's SDKSettings.plist as a binary plist, the format Xcode ships (sweetpad's build-settings catalog reads
/// only that; Swift Build, xcrun and the rest read both)
pub fn binary_sdk_settings(bundle: &Path, say: Say) -> Result<()> {
    for sdk in sdk_dirs(bundle) {
        let p = sdk.join("SDKSettings.plist");
        if p.is_file() && !std::fs::read(&p)?.starts_with(b"bplist00") {
            write_plist(&p, &read_plist(&p)?, true)?;
            say(&format!("swiftbuild: {} now a binary plist", p.strip_prefix(bundle).unwrap_or(&p).display()));
        }
    }
    Ok(())
}

/// The SDK tools where Swift Build and xtool look for them: each platform's Developer/usr/bin. actool is built from
/// tools/dev/actool (Swift); ibtool, momc, mapc and xcstringstool are `x86sim tool` wrappers (tools.rs).
pub fn sdk_tools(bundle: &Path) -> Result<()> {
    let actool = actool_bin();
    let platforms = bundle.join("Developer/Platforms");
    for p in tools::PLATFORMS {
        // iPhoneOS and MacOSX always (xtool's own platforms); the others when the SDK has them
        if !matches!(*p, "iPhoneOS" | "MacOSX") && !platforms.join(format!("{p}.platform")).is_dir() {
            continue;
        }
        let bin = platforms.join(format!("{p}.platform/Developer/usr/bin"));
        std::fs::create_dir_all(&bin)?;
        if actool.is_file() {
            install(&actool, &bin.join("actool"), 0o755)?;
        }
        // the Python modules older installs put beside their Python ibtool
        for f in ["nibarchive.py", "keyorder.py", "xcstrings_symbols.py", "ibmac.py"] {
            let _ = std::fs::remove_file(bin.join(f));
        }
    }
    tools::write_wrappers()?;
    Ok(())
}

/// Where actool is built (out of the source tree, which an AppImage keeps read-only)
fn actool_build() -> PathBuf {
    home().join(".cache/omarchy-apple-dev/actool-build")
}

pub(crate) fn actool_bin() -> PathBuf {
    actool_build().join("release/actool")
}

/// A hash of tools/dev/actool's files: the built actool's stamp (actool_build()/stamp)
fn actool_source() -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for (rel, f) in crate::diagnose::files_under(&assets().join("actool")) {
        h.update(rel.as_bytes());
        h.update(std::fs::read(&f).unwrap_or_default());
    }
    format!("{:x}", h.finalize())
}

/// Builds actool (tools/dev/actool, a Swift package) unless the build is of these sources; returns it
pub fn build_actool(say: Say) -> Result<PathBuf> {
    let (pkg, stamp, src) = (assets().join("actool"), actool_build().join("stamp"), actool_source());
    if !actool_bin().is_file() || std::fs::read_to_string(&stamp).ok().as_deref() != Some(src.as_str()) {
        swift_build(&pkg, &["-c", "release", "--product", "actool", "--package-path", &pkg.to_string_lossy(), "--scratch-path", &actool_build().to_string_lossy()], say)?;
        std::fs::write(&stamp, &src)?;
    }
    Ok(actool_bin())
}

/// An install made before actool moved to tools/dev built it from the same pinned sources into the SDK bundle: that
/// one is kept as this build (repair re-registers the bundle, and rebuilding would fetch its packages again)
pub fn keep_installed_actool() -> Result<()> {
    let have = tools::dirs(tools::Place::SdkPlatforms).into_iter().map(|d| d.join("actool")).find(|p| p.is_file());
    if let (false, Some(a)) = (actool_bin().is_file(), have) {
        std::fs::create_dir_all(actool_bin().parent().unwrap())?;
        install(&a, &actool_bin(), 0o755)?;
        std::fs::write(actool_build().join("stamp"), actool_source())?;
    }
    Ok(())
}

/// Builds actool and installs the SDK tools; patches the SDK and the toolchain for Swift Build on Linux
pub fn install_darwin_tools(say: Say) -> Result<()> {
    let bundle = sdk_bundle();
    build_actool(say)?;
    sdk_tools(&bundle)?;
    patch_sdk(&bundle)?;
    for w in patch_toolchain(&toolchain_root()?)? {
        say(&w);
    }
    say(&format!("Installed actool, xcstringstool, momc, mapc and ibtool into {}", bundle.join("Developer/Platforms/*.platform/Developer/usr/bin").display()));
    Ok(())
}

/// .strings copies' input encoding: the file's own (the project's, or its byte order mark: xcodebuild's PIF fixes),
/// else UTF-8. Swift Build detects encodings only on macOS
pub const STRINGS_INPUT_ENCODING: &str = "$(InputFileTextEncoding:default=utf-8)";

/// The SDK's settings for Swift Build on Linux: .strings copies get an input encoding (STRINGS_INPUT_ENCODING) and
/// binary output; cross-import overlays on (StoreKit + SwiftUI = StoreView, ...); dylib links of
/// `type: .dynamic` products get the Swift runtime and -all_load (SwiftPM builds their modules as archives); no
/// text-based stubs (Linux has no tapi)
pub fn patch_sdk(bundle: &Path) -> Result<()> {
    for p in tools::PLATFORMS {
        let info = bundle.join(format!("Developer/Platforms/{p}.platform/Info.plist"));
        if info.is_file() {
            let mut d = read_plist(&info)?;
            dict(&mut d, "DefaultProperties").insert("STRINGS_FILE_INPUT_ENCODING".into(), STRINGS_INPUT_ENCODING.into());
            d.sort_keys();
            write_plist(&info, &d, false)?;
        }
    }
    let toolset = bundle.join("toolset-swb.json");
    let mut t: serde_json::Value = serde_json::from_slice(&std::fs::read(&toolset).with_context(|| toolset.display().to_string())?)?;
    t["swiftCompiler"]["extraCLIOptions"] = serde_json::json!(["-Xfrontend", "-enable-cross-import-overlays"]);
    t["linker"]["extraCLIOptions"] = serde_json::json!(["-lswiftCore", "-L/usr/lib/swift", "-all_load"]);
    let mut out = vec![];
    serde::Serialize::serialize(&t, &mut serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b"    ")))?;
    std::fs::write(&toolset, out)?;
    for sdk in sdk_dirs(bundle) {
        let j = sdk.join("SDKSettings.json");
        if j.is_file() {
            let mut d: serde_json::Value = serde_json::from_slice(&std::fs::read(&j)?)?;
            let dp = d.as_object_mut().context("SDKSettings.json")?.entry("DefaultProperties").or_insert_with(|| serde_json::json!({}));
            let dp = dp.as_object_mut().context("DefaultProperties")?;
            dp.insert("STRINGS_FILE_INPUT_ENCODING".into(), STRINGS_INPUT_ENCODING.into());
            dp.insert("STRINGS_FILE_OUTPUT_ENCODING".into(), "binary".into());
            dp.entry("GENERATE_INTERMEDIATE_TEXT_BASED_STUBS").or_insert("NO".into());
            dp.entry("GENERATE_TEXT_BASED_STUBS").or_insert("NO".into());
            std::fs::write(&j, serde_json::to_vec(&d)?)?;
        }
        let p = sdk.join("SDKSettings.plist");
        let raw = std::fs::read(&p).unwrap_or_default();
        let mut d = if raw.is_empty() { plist::Dictionary::new() } else { plist::from_bytes(&raw)? };
        let dp = dict(&mut d, "DefaultProperties");
        if raw.starts_with(b"bplist00") && dp.get("GENERATE_INTERMEDIATE_TEXT_BASED_STUBS").and_then(|v| v.as_string()) == Some("NO") {
            continue;
        }
        dp.insert("GENERATE_INTERMEDIATE_TEXT_BASED_STUBS".into(), "NO".into());
        dp.insert("GENERATE_TEXT_BASED_STUBS".into(), "NO".into());
        // binary, as Xcode ships it
        write_plist(&p, &d, true)?;
    }
    Ok(())
}

/// The spec defaults inside the Swift toolchain: the CopyStrings task cannot re-encode outside Darwin, so the input
/// encoding is spelled out and the output is binary. A root-owned toolchain is not changed: the warnings say what to
/// set instead.
pub fn patch_toolchain(root: &Path) -> Result<Vec<String>> {
    const FIXES: &[(&str, &[(&str, &str)])] = &[
        ("usr/share/pm/SwiftBuild_SWBUniversalPlatform.bundle/CopyStringsFile.xcspec", &[("STRINGS_FILE_INPUT_ENCODING", STRINGS_INPUT_ENCODING)]),
        ("usr/share/pm/SwiftBuild_SWBCore.bundle/CoreBuildSystem.xcspec", &[("STRINGS_FILE_OUTPUT_ENCODING", "binary")]),
        ("usr/share/pm/SwiftBuild_SWBCore.bundle/NativeBuildSystem.xcspec", &[("STRINGS_FILE_OUTPUT_ENCODING", "binary")]),
    ];
    let value = regex_lite::Regex::new(r#""[^"]*"\s*;"#).unwrap();
    let mut warn = vec![];
    for (rel, fixes) in FIXES {
        let p = root.join(rel);
        let Ok(old) = std::fs::read_to_string(&p) else { continue };
        let mut lines: Vec<String> = old.split('\n').map(String::from).collect();
        for (setting, v) in *fixes {
            let (quoted, bare) = (format!("Name = \"{setting}\";"), format!("Name = {setting};"));
            for i in 0..lines.len() {
                if lines[i].contains(&quoted) || lines[i].contains(&bare) {
                    if let Some(j) = (i + 1..(i + 12).min(lines.len())).find(|&j| lines[j].contains("DefaultValue =")) {
                        lines[j] = value.replace(&lines[j], regex_lite::NoExpand(&format!("\"{v}\";"))).into_owned();
                    }
                }
            }
        }
        let new = lines.join("\n");
        if new == old {
            continue;
        }
        if std::fs::write(&p, &new).is_err() {
            let (s, v): (Vec<_>, Vec<_>) = fixes.iter().copied().unzip();
            warn.push(format!("WARNING: {} is not writable; set its {} DefaultValue to {} as root", p.display(), s.join(", "), v.join(", ")));
        }
    }
    Ok(warn)
}

/// OpenAppleMacros at the pinned commit (+ tools/dev/patches: @State on a backticked property, @Entry on an optional
/// without a default, static @State) as the SDK's macro plugin server, its modules outranking the toolchain's through
/// empty plugin stubs
pub fn install_oam(say: Say) -> Result<()> {
    let p = pins::get("oam");
    let bundle = sdk_bundle();
    let src = home().join(".cache/omarchy-apple-dev").join(format!("oam-{}", p.commit));
    fetch_commit(&p.repo, &p.commit, &src)?;
    // every tools/dev/patches/OpenAppleMacros-*.patch, in name order, each once
    let mut patches: Vec<PathBuf> = std::fs::read_dir(assets().join("patches"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("OpenAppleMacros-") && n.to_string_lossy().ends_with(".patch")))
        .collect();
    patches.sort();
    for patch in &patches {
        let applied = Command::new("git").arg("-C").arg(&src).args(["apply", "--reverse", "--check"]).arg(patch).stderr(Stdio::null()).status()?.success();
        if !applied {
            super::pods::sh(Command::new("git").arg("-C").arg(&src).arg("apply").arg(patch))?;
        }
    }
    say(&format!("Building OpenAppleMacrosServer {} (first run: about 5 minutes)", p.commit));
    swift_build(&src, &["-c", "release", "--static-swift-stdlib", "--product", "OpenAppleMacrosServer"], say)?;
    install(&src.join(".build/release/OpenAppleMacrosServer"), &bundle.join("OpenAppleMacrosServer"), 0o755)?;
    let plugins = bundle.join("Developer/Platforms/iPhoneOS.platform/Developer/usr/lib/swift/host/plugins");
    std::fs::create_dir_all(&plugins)?;
    for f in ["libSwiftDataMacros.so", "libFoundationMacros.so"] {
        std::fs::write(plugins.join(f), b"")?;
    }
    Ok(())
}

/// After an SDK registration: the tools, the patches, the macro server
pub fn complete(say: Say) -> Result<()> {
    let mut c = tc_command("swift");
    c.args(["sdk", "list"]);
    stream(c, say)?;
    install_darwin_tools(say)?;
    install_oam(say)
}

/// Whether a darwin SDK bundle has Xcode's platform stub executables (each platform's Library/Application Support:
/// the MessagesApplicationExtensionStub Swift Build copies into iMessage app / sticker extensions). Bundles made
/// before the SDK step took them have none.
pub fn has_platform_support(bundle: &Path) -> bool {
    bundle.join("Developer/Platforms/iPhoneSimulator.platform").join(crate::xip::PLATFORM_SUPPORT).join("MessagesApplicationExtensionStub").is_dir()
}

/// The fix `dev status` and repair name when a bundle lacks the platform stubs and no Xcode.xip is at hand
pub const PLATFORM_SUPPORT_FIX: &str = "x86sim dev setup repair --xip /path/to/Xcode.xip (or x86sim ctl xip sdk-support /path/to/Xcode.xip)";

/// Xcode's platform stubs from XIP into the cached bundle repair registers (the newest with the pinned stamp) and into
/// the registered one: `xtool sdk install` copies the bundle, so stubs only in the registered copy are gone after the
/// next repair. The number of files taken.
pub fn add_platform_support(xip: &Path) -> Result<usize> {
    let registered = sdk_bundle();
    let cached = cached_bundles(&cache_dir()).into_iter().find(|c| current(c, &pins::get("xtool").sdk_stamp));
    let Some(cached) = cached else { return crate::xip::platform_support(xip, &registered) };
    let n = crate::xip::platform_support(xip, &cached)?;
    if registered.is_dir() {
        for e in std::fs::read_dir(cached.join("Developer/Platforms"))?.flatten() {
            let src = e.path().join(crate::xip::PLATFORM_SUPPORT);
            let platform = registered.join("Developer/Platforms").join(e.file_name());
            let dest = platform.join(crate::xip::PLATFORM_SUPPORT);
            if src.is_dir() && platform.is_dir() {
                let _ = std::fs::remove_dir_all(&dest);
                std::fs::create_dir_all(dest.parent().unwrap_or(&platform))?;
                super::pods::sh(Command::new("cp").arg("-a").arg(&src).arg(&dest))?;
            }
        }
    }
    Ok(n)
}

/// Setup and repair: a registered bundle without the platform stubs gets them from XIP/Xcode.app, else from
/// the source last typed in (settings) or ~/xcode-apple-sdk-src/Xcode.app; with none, a note says what to run.
pub fn backfill_platform_support(bundle: &Path, xip: Option<&Path>, say: Say) {
    if !bundle.exists() || has_platform_support(bundle) {
        return;
    }
    let recorded = PathBuf::from(super::super::load_settings().xip);
    let usable = |p: &Path| p.is_file() || p.is_dir();
    let Some(x) = xip.map(Path::to_path_buf).filter(|p| usable(p)).or_else(|| Some(recorded).filter(|p| usable(p))).or_else(source_app) else {
        say(&format!("The SDK has no platform stub executables (MessagesApplicationExtensionStub), so iMessage app and sticker extensions won't build, and no Xcode.xip is at hand to read them from: {PLATFORM_SUPPORT_FIX}"));
        return;
    };
    match add_platform_support(&x) {
        Ok(n) => say(&format!("Xcode's platform stubs: {n} files from {}", x.display())),
        Err(e) => say(&format!("could not read the platforms' Library/Application Support from {} ({e:#}): {PLATFORM_SUPPORT_FIX}", x.display())),
    }
}

/// What a toolchain swap left behind
pub fn survive_status(from: &str, say: Say) {
    say("-- Survive status --");
    say(&format!("SDK: re-registered from {from}"));
    let paired = std::fs::read_dir(home().join(".pymobiledevice3")).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "plist"));
    say(&if paired { format!("pairing: intact at {}", home().join(".pymobiledevice3").display()) } else { "pairing: no records yet (plug the iPhone once; nothing is lost here by a swap)".into() });
    // xtool reads its sign-in only from ~/.config/xtool/data/XTLAuthToken (not XDG_CONFIG_HOME)
    let token = home().join(".config/xtool/data/XTLAuthToken");
    say(&if token.exists() { format!("auth: token file at {}", token.display()) } else { "auth: missing — run: x86sim dev auth".into() });
    if std::fs::read_dir(home().join(".local/share/xtool")).is_ok_and(|mut d| d.next().is_some()) {
        say(&format!("auth: {} is an older xtool's sign-in, not read by this one", home().join(".local/share/xtool").display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a swift on PATH outside its toolchain (swiftly's proxy) is resolved through the compiler's own answer, asked
    /// as `swift` (argv[0]) from / (no .swift-version of the current folder); a proxy that fails says why
    #[test]
    fn toolchain_root_through_a_proxy() {
        use std::os::unix::fs::PermissionsExt;
        // (TMPDIR must allow running the proxy script: set it elsewhere for a noexec /tmp)
        let t = std::env::temp_dir().join(format!("tcroot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (tc, proxy) = (t.join("toolchains/6.4.3"), t.join("swiftly/bin"));
        for d in [tc.join("usr/bin"), tc.join("usr/lib/swift"), proxy.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(tc.join("usr/bin/swift-frontend"), b"").unwrap();
        std::fs::write(tc.join("usr/bin/swift"), b"").unwrap();
        assert_eq!(root_of(&tc.join("usr/bin/swift")).unwrap(), std::fs::canonicalize(&tc).unwrap(), "a swift inside its toolchain");
        let res = std::fs::canonicalize(tc.join("usr/lib/swift")).unwrap();
        let swiftly = t.join("swiftly/swiftly");
        let script = format!(
            "#!/bin/sh\n[ \"${{0##*/}}\" = swift ] || {{ echo \"run as $0\" >&2; exit 1; }}\n\
             [ \"$(pwd)\" = / ] || {{ echo \"run in $(pwd)\" >&2; exit 1; }}\n\
             echo '{{\"paths\": {{\"runtimeResourcePath\": \"{}\"}}}}'\n",
            res.display()
        );
        std::fs::write(&swiftly, script).unwrap();
        std::fs::set_permissions(&swiftly, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&swiftly, proxy.join("swift")).unwrap();
        assert_eq!(root_of(&proxy.join("swift")).unwrap(), std::fs::canonicalize(&tc).unwrap(), "swiftly's proxy");
        std::fs::write(&swiftly, "#!/bin/sh\necho 'no toolchain is in use' >&2\nexit 1\n").unwrap();
        let e = format!("{:#}", root_of(&proxy.join("swift")).unwrap_err());
        assert!(e.contains("no toolchain is in use"), "{e}");
        std::fs::remove_dir_all(&t).unwrap();
    }

    const EXP: &str = "epoch=6,darwinTools=1.2.0-x86sim.1,oam=1.4.1";
    const STALE: &str = "epoch=3,darwinTools=1.0.0,oam=1.3.0";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("x86sim-sdkstate-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sdk(dir: &Path, stamp: Option<&str>) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        if let Some(s) = stamp {
            std::fs::write(dir.join("darwin-sdk-version.txt"), format!("{s}\n")).unwrap();
        }
        dir.to_path_buf()
    }

    // tools/sdk-state.sh and the fork's tests/sdk-state/check.sh cases
    #[test]
    fn stamps() {
        let t = tmp("stamps");
        assert_eq!(pins::get("xtool").sdk_stamp, EXP);
        let cur = sdk(&t.join("cur"), Some(EXP));
        assert!(current(&cur, EXP), "stamp equal: current");
        assert_eq!(stamp(&cur), EXP, "newline trimmed");
        assert!(!current(&sdk(&t.join("old"), Some(STALE)), EXP), "older stamp: stale");
        assert!(!current(&sdk(&t.join("nover"), None), EXP), "no stamp file: stale");
        assert!(!current(&t.join("absent"), EXP), "missing dir: stale");
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn platform_support_check() {
        let t = tmp("stubs");
        let b = sdk(&t.join("b"), Some(EXP));
        assert!(!has_platform_support(&b), "a bundle made before the step: none");
        std::fs::create_dir_all(b.join("Developer/Platforms/iPhoneSimulator.platform/Library/Application Support/MessagesApplicationExtensionStub")).unwrap();
        assert!(has_platform_support(&b));
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn appledouble() {
        let t = tmp("appledouble");
        let sdks = t.join("Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs");
        std::fs::create_dir_all(sdks.join("iPhoneOS.sdk")).unwrap();
        let ad = [0x00, 0x05, 0x16, 0x07, 0, 2, 0, 0];
        std::fs::write(sdks.join("._iPhoneOS.sdk"), ad).unwrap();
        std::fs::write(sdks.join("iPhoneOS.sdk/._SDKSettings.json"), ad).unwrap();
        // kept: a ._ file without the magic, a short one, a ._ directory, a link, an ordinary file
        std::fs::write(sdks.join("._notes"), b"plain text").unwrap();
        std::fs::write(sdks.join("._x"), [0x00, 0x05]).unwrap();
        std::fs::create_dir(sdks.join("._dir")).unwrap();
        std::os::unix::fs::symlink("._iPhoneOS.sdk", sdks.join("._link")).unwrap();
        std::fs::write(sdks.join("iPhoneOS.sdk/SDKSettings.json"), ad).unwrap();
        assert_eq!(remove_appledouble(&t.join("Xcode.app")).unwrap(), 2);
        assert!(!sdks.join("._iPhoneOS.sdk").exists() && !sdks.join("iPhoneOS.sdk/._SDKSettings.json").exists());
        for kept in ["._notes", "._x", "._dir", "iPhoneOS.sdk/SDKSettings.json"] {
            assert!(sdks.join(kept).exists(), "{kept} kept");
        }
        assert!(sdks.join("._link").symlink_metadata().is_ok(), "link kept");
        assert_eq!(remove_appledouble(&t.join("Xcode.app")).unwrap(), 0, "second run: nothing left");
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn setup_step() {
        let t = tmp("step");
        let (cur, old, nover) = (sdk(&t.join("cur"), Some(EXP)), sdk(&t.join("old"), Some(STALE)), sdk(&t.join("nover"), None));
        let xip = t.join("Xcode.xip");
        std::fs::write(&xip, b"").unwrap();
        let app = sdk(&t.join("src/Xcode.app"), None);
        // current: skipped, no build
        assert_eq!(plan(true, &cur, EXP, Some(&xip), None), (None, Plan::Keep));
        // stale + xip: a note, rebuilt
        let (n, p) = plan(true, &old, EXP, Some(&xip), None);
        assert!(n.unwrap().contains("older xtool"));
        assert_eq!(p, Plan::Build(Source::Xip(xip.clone())));
        // stale + Xcode.app: rebuilt (via app parameter or passed directly)
        assert_eq!(plan(true, &old, EXP, None, Some(&app)).1, Plan::Build(Source::App(app.clone())));
        assert_eq!(plan(true, &old, EXP, Some(&app), None).1, Plan::Build(Source::App(app.clone())));
        // stale, no source: asks for the xip (no skip)
        assert_eq!(plan(true, &old, EXP, None, None).1, Plan::NoSource);
        // no stamp + xip: rebuilt
        assert_eq!(plan(true, &nover, EXP, Some(&xip), None).1, Plan::Build(Source::Xip(xip.clone())));
        // none registered + xip / Xcode.app: rebuilt, no stale note
        assert_eq!(plan(false, &t.join("absent"), EXP, Some(&xip), None), (None, Plan::Build(Source::Xip(xip.clone()))));
        assert_eq!(plan(false, &t.join("absent"), EXP, Some(&app), None), (None, Plan::Build(Source::App(app))));
        // an xip path that is not a file or directory is no source
        assert_eq!(plan(false, &t.join("absent"), EXP, Some(&t.join("nope.xip")), None).1, Plan::NoSource);
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn platform_support_from_xcode_app() {
        let t = tmp("app-stubs");
        let app = t.join("Xcode.app");
        let src_stub = app.join("Contents/Developer/Platforms/iPhoneSimulator.platform").join(crate::xip::PLATFORM_SUPPORT).join("MessagesApplicationExtensionStub");
        std::fs::create_dir_all(&src_stub).unwrap();
        std::fs::write(src_stub.join("MessagesApplicationExtensionStub"), b"stub-bin").unwrap();
        let bundle = sdk(&t.join("darwin.xtoolsdk"), Some(EXP));
        assert!(!has_platform_support(&bundle));
        assert_eq!(crate::xip::platform_support(&app, &bundle).unwrap(), 1);
        assert!(has_platform_support(&bundle));
        assert_eq!(
            std::fs::read(bundle.join("Developer/Platforms/iPhoneSimulator.platform").join(crate::xip::PLATFORM_SUPPORT).join("MessagesApplicationExtensionStub/MessagesApplicationExtensionStub")).unwrap(),
            b"stub-bin"
        );
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn repair_step() {
        let t = tmp("repair");
        let xip = t.join("Xcode.xip");
        std::fs::write(&xip, b"").unwrap();
        let app = sdk(&t.join("src/Xcode.app"), None);
        let cc = sdk(&t.join("cc/darwin-iPhoneOS99.xtoolsdk"), Some(EXP));
        sdk(&t.join("cs/darwin-iPhoneOS99.xtoolsdk"), Some(STALE));
        // cache current: registered
        assert_eq!(repair_plan(&t.join("cc"), EXP, None, None), (None, Plan::Register(cc)));
        // cache stale, no xip: not registered, says so
        let (n, p) = repair_plan(&t.join("cs"), EXP, None, None);
        assert!(n.unwrap().contains("older xtool"));
        assert_eq!(p, Plan::NoSource);
        // the newest stale, an older current: the older registered
        let older = sdk(&t.join("cm/darwin-iPhoneOS98.xtoolsdk"), Some(EXP));
        let f = std::fs::File::open(&older).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
        sdk(&t.join("cm/darwin-iPhoneOS99.xtoolsdk"), Some(STALE));
        assert_eq!(repair_plan(&t.join("cm"), EXP, None, None).1, Plan::Register(older));
        // cache stale + xip / Xcode.app: rebuilt, the stale one not registered
        assert_eq!(repair_plan(&t.join("cs"), EXP, Some(&xip), None).1, Plan::Build(Source::Xip(xip.clone())));
        assert_eq!(repair_plan(&t.join("cs"), EXP, None, Some(&app)).1, Plan::Build(Source::App(app.clone())));
        // no cache + Xcode.app: rebuilt
        assert_eq!(repair_plan(&t.join("cx"), EXP, None, Some(&app)).1, Plan::Build(Source::App(app)));
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn toolchain_spec_defaults() {
        let t = tmp("xcspec");
        let p = t.join("usr/share/pm/SwiftBuild_SWBCore.bundle/CoreBuildSystem.xcspec");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let spec = "    {\n        Name = \"STRINGS_FILE_OUTPUT_ENCODING\";\n        Type = String;\n        DefaultValue = \"UTF-16\";\n    },\n    { Name = OTHER; DefaultValue = \"x\"; }";
        std::fs::write(&p, spec).unwrap();
        assert!(patch_toolchain(&t).unwrap().is_empty());
        let got = std::fs::read_to_string(&p).unwrap();
        assert!(got.contains("DefaultValue = \"binary\";") && got.contains("DefaultValue = \"x\";"), "{got}");
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn sdk_patches() {
        let t = tmp("patch");
        let plat = t.join("Developer/Platforms/iPhoneOS.platform");
        let sdkd = plat.join("Developer/SDKs/iPhoneOS27.2.sdk");
        std::fs::create_dir_all(&sdkd).unwrap();
        std::os::unix::fs::symlink("iPhoneOS27.2.sdk", plat.join("Developer/SDKs/iPhoneOS.sdk")).unwrap();
        let mut info = plist::Dictionary::new();
        info.insert("Name".into(), "iphoneos".into());
        plist::to_file_xml(plat.join("Info.plist"), &info).unwrap();
        std::fs::write(t.join("toolset-swb.json"), r#"{"schemaVersion":"1.0","linker":{"path":"ld64.lld"}}"#).unwrap();
        std::fs::write(sdkd.join("SDKSettings.json"), r#"{"Version":"27.2","DefaultProperties":{"GENERATE_TEXT_BASED_STUBS":"YES"}}"#).unwrap();
        plist::to_file_xml(sdkd.join("SDKSettings.plist"), &info).unwrap();
        patch_sdk(&t).unwrap();
        let i: plist::Dictionary = plist::from_file(plat.join("Info.plist")).unwrap();
        assert_eq!(i["DefaultProperties"].as_dictionary().unwrap()["STRINGS_FILE_INPUT_ENCODING"].as_string(), Some(STRINGS_INPUT_ENCODING));
        let ts: serde_json::Value = serde_json::from_slice(&std::fs::read(t.join("toolset-swb.json")).unwrap()).unwrap();
        assert_eq!(ts["linker"]["path"], "ld64.lld");
        assert_eq!(ts["linker"]["extraCLIOptions"][2], "-all_load");
        assert_eq!(ts["swiftCompiler"]["extraCLIOptions"][1], "-enable-cross-import-overlays");
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(sdkd.join("SDKSettings.json")).unwrap()).unwrap();
        // setdefault: a value already there stays
        assert_eq!(j["DefaultProperties"]["GENERATE_TEXT_BASED_STUBS"], "YES");
        assert_eq!(j["DefaultProperties"]["STRINGS_FILE_OUTPUT_ENCODING"], "binary");
        let raw = std::fs::read(sdkd.join("SDKSettings.plist")).unwrap();
        assert!(raw.starts_with(b"bplist00"));
        let s: plist::Dictionary = plist::from_bytes(&raw).unwrap();
        assert_eq!(s["Name"].as_string(), Some("iphoneos"));
        assert_eq!(s["DefaultProperties"].as_dictionary().unwrap()["GENERATE_TEXT_BASED_STUBS"].as_string(), Some("NO"));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
