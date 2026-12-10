//! The programs around the stand-in that others run by name or path: sweetpad's swbuild wrapper (swbuild-events) and
//! provisioning adjuster (xcode-provisioning), the ld Swift Build's clang finds on PATH, Apple's tools first on Swift
//! Build's PATH (codesign's lines around sweetpad's; x86Sim's own App Intents processors, appintentsmetadataprocessor
//! and appintentsnltrainingprocessor, in place of sweetpad's; actool through ASSETCATALOG_EXEC), xcode-select and fastlane. Their wrappers are `x86sim tool` files in shim dirs ([`crate::dev::tools`]); the stand-in writes the ones
//! it hands to sweetpad itself, so a build works right after an update.
//!
//! The environment between the stand-in and these children is their private protocol:
//! X86SIM_SWIFT_EXEC_MANIFEST, X86SIM_SWBUILD_{REAL,EVENTS,CONTINUE_AFTER_ERRORS,TOOL_LINES,XCODE_PROVISIONING}, X86SIM_PROVISIONING_{REAL,LOG,AS_IS}.
use crate::dev::tools::strings;
use crate::dev::tools::{self, Place};
use crate::dev::var as env;
use crate::macho::{le32, Fat, LoadCommands, MH_MAGIC_64};
use anyhow::{Context, Result};
use plist::Value;
use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn shim(dir: &'static str, name: &str) -> Result<PathBuf> {
    let d = &tools::dirs(Place::Shims(dir))[0];
    tools::write_wrapper(d, name)?;
    Ok(d.join(tools::file_name(name)))
}

/// sweetpad's SWEETPAD_SWBUILD
pub fn swbuild_events() -> Result<PathBuf> {
    shim("swiftbuild", "swbuild-events")
}

/// the dir with the stand-in's ld, first on Swift Build's PATH
pub fn ld_dir() -> Result<PathBuf> {
    Ok(shim("swiftbuild-bin", "ld@swiftbuild")?.parent().unwrap().to_path_buf())
}

/// What CocoaPods' scripts ask of a Mac (plutil, ditto, ...), second on Swift Build's PATH
pub fn cocoapods_shims() -> Result<PathBuf> {
    tools::ready(Place::Shims("cocoapods"))
}

/// the Apple tools' dir (codesign, strip, the App Intents processors, intentbuilderc, actool)
fn tool_lines_dir() -> Result<PathBuf> {
    for n in ["codesign@lines", "strip@lines", "appintentsmetadataprocessor", "appintentsnltrainingprocessor", "intentbuilderc", "actool"] {
        shim("apple-tool-lines", n)?;
    }
    Ok(tools::dirs(Place::Shims("apple-tool-lines"))[0].clone())
}

// ------------------------------------------------------------------------------------------------ swbuild-events

/// x86Sim's own variables that change from run to run and that Swift Build and its tools do not read: Swift Build
/// keys its build description by its environment too, so they would make every build a new description
const PER_RUN: [&str; 4] = ["X86SIM_SWBUILD_EVENTS", "X86SIM_SWBUILD_REAL", "X86SIM_XCODEBUILD_NOTES", "XCODEBUILD_SWBUILD_EVENTS"];

/// The command that runs sweetpad (sweetpad::run) in a user and mount namespace (bwrap) where
/// - /usr/bin and /usr/libexec are tmp overlays with the Mac's commands (macos::overlays): Swift Build has its client (sweetpad) run
///   `/usr/bin/what -q coremlc` for coremlc's version, and Linux has no `what`; script phases find shasum, a grep
///   that reads `\d` as BSD grep does and /usr/libexec/PlistBuddy;
/// - macOS executables run, under Darling (macos.rs): the namespace's own binfmt_misc (`x86sim tool binfmt`, root there
///   with CAP_SYS_ADMIN, runs sweetpad as the user in a namespace below) hands them to `x86sim tool macho`.
/// - Swift Build's universal platform (the first dir on script phases' PATH) is a tmp overlay with x86Sim's `swift`;
/// - /private/tmp, /private/var and /private/etc are the Mac's names for /tmp, /var and /etc.
/// The wrappers are in DIR, this build's own (macos::wrappers): nothing outside the namespace changes, and builds by
/// other x86sim binaries never see them. Darling runs rootless inside it. None when bwrap cannot make the namespace
/// (the build then runs without it, with a line saying why)
pub fn namespace(dir: &Path) -> Option<(PathBuf, Vec<String>)> {
    let bwrap = crate::dev::which("bwrap")?;
    if let Err(e) = crate::dev::macos::wrappers(dir) {
        eprintln!("x86sim: {e:#}");
        return None;
    }
    // the host's root entry by entry (its symlinks as they are), and the Mac's /private: tmp, var and etc, which
    // script phases name (openHAB's SwiftFormat / SwiftLint caches in /private/tmp)
    let mut a: Vec<String> = vec![];
    for e in std::fs::read_dir("/").ok()?.flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        match std::fs::read_link(&p) {
            Ok(t) => a.extend(["--symlink".into(), t.display().to_string(), format!("/{name}")]),
            Err(_) if p.is_dir() => a.extend(["--dev-bind".into(), p.display().to_string(), format!("/{name}")]),
            Err(_) => {}
        }
    }
    if !std::path::Path::new("/private").exists() {
        a.extend(["--dir", "/private"].map(String::from));
        for d in ["tmp", "var", "etc"] {
            a.extend(["--symlink".into(), format!("/{d}"), format!("/private/{d}")]);
        }
    }
    // root in the namespace (binfmt_misc's register file is its root's); `tool binfmt` runs sweetpad as the user again
    a.extend(["--uid", "0", "--gid", "0"].map(String::from));
    for (over, binds) in crate::dev::macos::overlays(dir)? {
        let over = over.display().to_string();
        a.extend(["--overlay-src".into(), over.clone(), "--tmp-overlay".into(), over]);
        for (file, at) in binds {
            a.extend(["--ro-bind".into(), file.display().to_string(), at.display().to_string()]);
        }
    }
    a.extend(["--cap-add", "CAP_SYS_ADMIN", "--cap-add", "CAP_SETFCAP", "--die-with-parent", "--"].map(String::from));
    a.extend([tools::exe().display().to_string(), "tool".into(), "binfmt".into(), dir.join("macho").display().to_string()]);
    let ok = Command::new(&bwrap).args(&a).args(["/bin/sh", "-c", "test -x /usr/bin/what && test -x /usr/libexec/PlistBuddy && test -d /private/tmp/ && test -e /proc/sys/fs/binfmt_misc/macho-x86_64 && echo 7 | grep -q '^\\d$'"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("{}", bwrap_unavailable_note(crate::setup::apparmor_userns_restricted()));
        return None;
    }
    Some((bwrap, a))
}

fn bwrap_unavailable_note(apparmor: bool) -> &'static str {
    if apparmor {
        "x86sim: bwrap cannot give Swift Build its namespace here (AppArmor restricts unprivileged user namespaces: kernel.apparmor_restrict_unprivileged_userns=1; allow with: sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0); Core ML models and macOS programs in script phases will not build"
    } else {
        "x86sim: bwrap cannot give Swift Build its namespace here (unprivileged user namespaces with overlayfs and binfmt_misc are needed); Core ML models and macOS programs in script phases will not build"
    }
}

/// The build parameters (and the request that carries them) as Swift Build should read them:
/// - sweetpad's SWIFT_SDK_TOOLSETS overrides name its toolset.json in the derived data unquoted, and Swift Build
///   splits that list setting at spaces: Xcode's DerivedData folder is named after the project ("Backyard
///   Birds-<hash>"). A value with whitespace is quoted;
/// - ASSETCATALOG_EXEC, sweetpad's actool, becomes `actool` (x86Sim's: asset catalogs and symbols as Xcode compiles them)
fn fix_parameters(file: &Path, actool: Option<&Path>) -> Result<()> {
    let Ok(mut doc) = std::fs::read(file).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<serde_json::Value>(&b)?)) else { return Ok(()) };
    let mut changed = false;
    for ptr in ["/overrides/commandLine/table", "/parameters/overrides/commandLine/table"] {
        for (k, v) in doc.pointer_mut(ptr).and_then(|t| t.as_object_mut()).into_iter().flatten() {
            if let Some(a) = actool.map(|a| a.display().to_string()).filter(|a| k == "ASSETCATALOG_EXEC" && v.as_str() != Some(a)) {
                *v = a.into();
                changed = true;
            }
            let Some(s) = v.as_str().filter(|s| k.starts_with("SWIFT_SDK_TOOLSETS") && s.contains(char::is_whitespace) && !s.starts_with('"')) else { continue };
            *v = format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")).into();
            changed = true;
        }
    }
    if changed {
        let tmp = file.with_extension("json.x86sim-tmp");
        std::fs::write(&tmp, serde_json::to_vec(&doc)?)?;
        std::fs::rename(&tmp, file)?;
    }
    Ok(())
}

/// What Xcode's project description has and sweetpad's PIF lacks, added before Swift Build reads it (the PIF file is
/// rewritten only when that changes it):
/// - Core ML models' generated classes: a model in a Sources phase gets Xcode's default code generation visibility,
///   "project" (an internal Swift class, no headers copied), where the PIF names none (no code generation);
/// - a .strings file's encoding when it starts with a UTF-16 or UTF-32 byte order mark and the project names none:
///   Xcode reads it from the file, and Swift Build detects encodings only on macOS (the SDK's default here is UTF-8);
/// - a Swift package's project is a package (isPackage): without it Swift Build does not take a package product in a
///   Link Binary phase for the package product it is, evaluates its name ($(WRAPPER_NAME)) as the linking target's
///   own product and makes the target depend on another target with that product name (Backyard Birds' watch app on
///   its iPhone app, a dependency cycle). For the same reason a package framework product named $(WRAPPER_NAME) gets
///   its concrete name (<PRODUCT_NAME>.framework, when every configuration names the same product): Swift Build
///   resolves a Link Binary entry's name in the linking target's scope, where $(WRAPPER_NAME) is that target's own
/// - a target depends on every package product in its Link Binary phase: sweetpad makes dependencies only of the
///   project's packageProductDependencies, which Xcode completes from the phase (Signal's SignalServiceKit links
///   CocoaLumberjack there only). Without the dependency the product is not built first and its imparted settings
///   (header search paths, module map) never reach the target.
/// - an Icon Composer icon typed wrapper.icon (XcodeGen's and Tuist's type for .icon) is one, folder.iconcomposer.icon:
///   Xcode gives it to actool (Element X's AppIcon.icon), Swift Build takes the PIF's type as it is
/// - an XCFramework a target has as a member of a synchronized folder is linked (Link Binary phase), as Xcode files a
///   folder's frameworks; sweetpad puts it in Copy Bundle Resources. Provenance's app embeds the FFmpeg XCFrameworks of
///   its Dependencies folder that a package's binary targets name too: Swift Build embeds a package's framework only
///   when the app does not link it already, so without the link it plans the copy twice ("Unexpected duplicate tasks")
/// - a package's deployment targets for the platforms it does not declare follow its iOS one (aligned_deployment_targets)
fn fix_pif(pif: &Path) -> Result<()> {
    let Ok(mut doc) = std::fs::read(pif).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<serde_json::Value>(&b)?)) else { return Ok(()) };
    fn models(v: &serde_json::Value, out: &mut std::collections::HashSet<String>) {
        match v {
            serde_json::Value::Object(o) => {
                if let (Some(t), Some(g)) = (o.get("fileType").and_then(|t| t.as_str()), o.get("guid").and_then(|g| g.as_str())) {
                    if matches!(t, "file.mlmodel" | "folder.mlpackage") {
                        out.insert(g.to_string());
                    }
                }
                o.values().for_each(|v| models(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| models(v, out)),
            _ => {}
        }
    }
    /// The group tree's .strings files under NODE (its parent's folder DIR, the project's ROOT)
    fn strings_encodings(node: &mut serde_json::Value, dir: &Path, root: &Path) -> bool {
        let path = node["path"].as_str().unwrap_or("");
        let here = match node["sourceTree"].as_str() {
            Some("<group>") => dir.join(path),
            Some("<absolute>") => PathBuf::from(path),
            Some("SOURCE_ROOT") => root.join(path),
            _ => return false,
        };
        if node["type"] == "file" && node["fileType"] == "text.plist.strings" && node.get("fileTextEncoding").is_none() {
            let mut head = [0u8; 4];
            let n = std::fs::File::open(&here).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
            let enc = match &head[..n] {
                [0xff, 0xfe, 0, 0] | [0, 0, 0xfe, 0xff] => "utf-32",
                [0xff, 0xfe, ..] | [0xfe, 0xff, ..] => "utf-16",
                _ => return false,
            };
            node["fileTextEncoding"] = enc.into();
            return true;
        }
        let mut changed = false;
        for c in node.get_mut("children").and_then(|c| c.as_array_mut()).into_iter().flatten() {
            changed |= strings_encodings(c, &here, root);
        }
        changed
    }
    fn icons(v: &mut serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(o) => {
                let mut changed = false;
                if o.get("fileType").and_then(|t| t.as_str()) == Some("wrapper.icon") {
                    o.insert("fileType".into(), "folder.iconcomposer.icon".into());
                    changed = true;
                }
                o.values_mut().fold(changed, |c, v| icons(v) | c)
            }
            serde_json::Value::Array(a) => a.iter_mut().fold(false, |c, v| icons(v) | c),
            _ => false,
        }
    }
    /// the file references of XCFrameworks
    fn xcframeworks(v: &serde_json::Value, out: &mut std::collections::HashSet<String>) {
        match v {
            serde_json::Value::Object(o) => {
                if let (Some("wrapper.xcframework"), Some(g)) = (o.get("fileType").and_then(|t| t.as_str()), o.get("guid").and_then(|g| g.as_str())) {
                    out.insert(g.to_string());
                }
                o.values().for_each(|v| xcframeworks(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| xcframeworks(v, out)),
            _ => {}
        }
    }
    let mut refs = std::collections::HashSet::new();
    models(&doc, &mut refs);
    let mut xcfws = std::collections::HashSet::new();
    xcframeworks(&doc, &mut xcfws);
    // Swift Build keeps PIF objects by signature (a content hash), also from one build to the next, and objects name
    // their children by it: a changed target gets a new one, and so do the project and workspace that list it. The new
    // one hashes the changed contents: the same project fixed another way (a newer x86Sim) is another object
    let mut renamed: std::collections::HashMap<String, String> = Default::default();
    let resign = |sig: &str, contents: &serde_json::Value| -> String {
        use md5::Digest;
        let h: String = md5::Md5::digest(format!("{sig}:{contents}")).iter().map(|b| format!("{b:02x}")).collect();
        match sig.split_once("hash=") {
            Some((head, _)) => format!("{head}hash={h}"),
            None => h,
        }
    };
    for obj in doc.as_array_mut().into_iter().flatten() {
        let mut changed = false;
        let package = obj["type"] == "project" && obj.pointer("/contents/path").and_then(|p| p.as_str()).is_some_and(|p| p.ends_with("/Package.swift"));
        if let (true, Some(c)) = (package, obj.get_mut("contents").and_then(|c| c.as_object_mut())) {
            if !c.contains_key("isPackage") {
                c.insert("isPackage".into(), "true".into());
                changed = true;
            }
        }
        if package {
            changed |= aligned_deployment_targets(obj, &pif.with_extension("manifests"));
        }
        if obj["type"] == "target" && obj.pointer("/contents/productReference/name").and_then(|n| n.as_str()) == Some("$(WRAPPER_NAME)") && obj.pointer("/contents/productTypeIdentifier").and_then(|t| t.as_str()) == Some("com.apple.product-type.framework") {
            let names: std::collections::BTreeSet<&str> = obj.pointer("/contents/buildConfigurations").and_then(|c| c.as_array()).into_iter().flatten().map(|c| c.pointer("/buildSettings/PRODUCT_NAME").and_then(|n| n.as_str()).unwrap_or("")).collect();
            if let Some(n) = names.first().filter(|n| names.len() == 1 && !n.is_empty() && !n.contains('$')).map(|n| format!("{n}.framework")) {
                obj["contents"]["productReference"]["name"] = n.into();
                changed = true;
            }
        }
        if let Some(root) = obj.pointer("/contents/projectDirectory").and_then(|d| d.as_str()).map(PathBuf::from) {
            if let Some(tree) = obj.pointer_mut("/contents/groupTree") {
                changed |= strings_encodings(tree, &root, &root);
                changed |= icons(tree);
            }
        }
        changed |= link_package_dependencies(obj);
        changed |= link_resource_xcframeworks(obj, &xcfws);
        let phases = obj.pointer_mut("/contents/buildPhases").and_then(|p| p.as_array_mut());
        for ph in phases.into_iter().flatten().filter(|p| p["type"] == "com.apple.buildphase.sources") {
            for bf in ph.get_mut("buildFiles").and_then(|b| b.as_array_mut()).into_iter().flatten() {
                let model = bf.get("fileReference").and_then(|r| r.as_str()).is_some_and(|r| refs.contains(r));
                if let (true, Some(o)) = (model, bf.as_object_mut()) {
                    if !o.contains_key("intentsCodegenVisibility") {
                        o.insert("intentsCodegenVisibility".into(), "project".into());
                        changed = true;
                    }
                }
            }
        }
        if let (true, Some(sig)) = (changed, obj["signature"].as_str().map(String::from)) {
            obj["signature"] = resign(&sig, &obj["contents"]).into();
            renamed.insert(sig, obj["signature"].as_str().unwrap().to_string());
        }
    }
    let changed = !renamed.is_empty();
    // (targets are listed by projects, projects by the workspace)
    for list in ["targets", "projects"] {
        for obj in doc.as_array_mut().into_iter().flatten() {
            let mut hit = false;
            for c in obj.pointer_mut(&format!("/contents/{list}")).and_then(|l| l.as_array_mut()).into_iter().flatten() {
                // (an object renamed twice: changed itself, then for a renamed child)
                let mut n = c.as_str().and_then(|s| renamed.get(s)).cloned();
                while let Some(next) = n.as_deref().and_then(|s| renamed.get(s)) {
                    n = Some(next.clone());
                }
                if let Some(n) = n {
                    *c = n.into();
                    hit = true;
                }
            }
            if let (true, Some(sig)) = (hit, obj["signature"].as_str().map(String::from)) {
                obj["signature"] = resign(&sig, &obj["contents"]).into();
                renamed.insert(sig, obj["signature"].as_str().unwrap().to_string());
            }
        }
    }
    if changed {
        let tmp = pif.with_extension("json.x86sim-tmp");
        std::fs::write(&tmp, serde_json::to_vec(&doc)?)?;
        std::fs::rename(&tmp, pif)?;
    }
    Ok(())
}

/// The platforms whose deployment target Xcode aligns with a package's iOS one: (manifest name, setting, the SDK with
/// the version map, the map)
const ALIGNED: [(&str, &str, &str, &str); 3] = [
    ("tvos", "TVOS_DEPLOYMENT_TARGET", "AppleTVSimulator", "iOS_tvOS"),
    ("watchos", "WATCHOS_DEPLOYMENT_TARGET", "WatchSimulator", "iOS_watchOS"),
    ("visionos", "XROS_DEPLOYMENT_TARGET", "XRSimulator", "iOS_visionOS"),
];

fn version(v: &str) -> Vec<u64> {
    v.split('.').map(|x| x.parse().unwrap_or(0)).collect()
}

/// IOS on another platform by the SDK's version map (its greatest iOS version up to IOS), as Xcode aligns versions
/// (iOS 17.6: tvOS 17.6, watchOS 10.6, visionOS 1.2)
fn aligned(sdk: &str, map: &str, ios: &str) -> Option<String> {
    let path = super::sweetpad::sdk_bundle().ok()?.join(format!("Developer/Platforms/{sdk}.platform/Developer/SDKs/{sdk}.sdk/SDKSettings.json"));
    let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let map = settings["VersionMap"][map].as_object()?;
    map.iter().filter(|(k, _)| version(k) <= version(ios)).max_by_key(|(k, _)| version(k)).and_then(|(_, v)| v.as_str()).map(String::from)
}

/// A package project's deployment targets for tvOS, watchOS and visionOS when its manifest does not declare them, as
/// Xcode's package description has them: aligned with its iOS one (`.iOS(.v17)` alone: tvOS 17.0, watchOS 10.0), where
/// SwiftPM's (sweetpad's) has the oldest each SDK supports (Xcode's build delegate answers SwiftPM's
/// suggestAlignedPlatformVersionGiveniOSVersion, the command line's answers none). The manifest (`swift package
/// dump-package`, its cache in SCRATCH) is read only when that would raise one; true when it changed the project
fn aligned_deployment_targets(obj: &mut serde_json::Value, scratch: &Path) -> bool {
    let Some(dir) = obj.pointer("/contents/path").and_then(|p| p.as_str()).and_then(|p| Path::new(p).parent()).map(Path::to_path_buf) else { return false };
    let Some(configs) = obj.pointer_mut("/contents/buildConfigurations").and_then(|c| c.as_array_mut()) else { return false };
    let raise: Vec<(usize, &str, String)> = configs
        .iter()
        .enumerate()
        .flat_map(|(i, c)| {
            let s = &c["buildSettings"];
            let ios = s["IPHONEOS_DEPLOYMENT_TARGET"].as_str().unwrap_or("").to_string();
            ALIGNED.iter().filter_map(move |(_, key, sdk, map)| {
                let v = aligned(sdk, map, &ios).filter(|v| s[*key].as_str().is_some_and(|now| version(v) > version(now)))?;
                Some((i, *key, v))
            })
        })
        .collect();
    if raise.is_empty() {
        return false;
    }
    let out = std::process::Command::new(crate::dev::shims::toolchain().join("swift"))
        .args(["package", "dump-package", "--package-path"])
        .arg(&dir)
        .arg("--scratch-path")
        .arg(scratch)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Some(manifest) = out.ok().filter(|o| o.status.success()).and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()) else { return false };
    let declared: Vec<&str> = manifest["platforms"].as_array().into_iter().flatten().filter_map(|p| p["platformName"].as_str()).collect();
    let mut changed = false;
    for (i, key, v) in raise {
        if !ALIGNED.iter().any(|(name, k, ..)| *k == key && declared.contains(name)) {
            configs[i]["buildSettings"][key] = v.into();
            changed = true;
        }
    }
    changed
}

/// Moves the XCFrameworks (file references XCFWS) in the target OBJ's Copy Bundle Resources phase to its Link Binary
/// phase (made when it has none); true when it moved one
fn link_resource_xcframeworks(obj: &mut serde_json::Value, xcfws: &std::collections::HashSet<String>) -> bool {
    let Some(phases) = obj.pointer_mut("/contents/buildPhases").and_then(|p| p.as_array_mut()) else { return false };
    let is_xcfw = |bf: &serde_json::Value| bf["fileReference"].as_str().is_some_and(|r| xcfws.contains(r));
    let mut moved = vec![];
    for ph in phases.iter_mut().filter(|p| p["type"] == "com.apple.buildphase.resources") {
        if let Some(files) = ph.get_mut("buildFiles").and_then(|b| b.as_array_mut()) {
            moved.extend(files.iter().filter(|bf| is_xcfw(bf)).cloned());
            files.retain(|bf| !is_xcfw(bf));
        }
    }
    if moved.is_empty() {
        return false;
    }
    if !phases.iter().any(|p| p["type"] == "com.apple.buildphase.frameworks") {
        let guid = format!("{}-x86sim-frameworks", obj_guid(phases));
        phases.push(serde_json::json!({"type": "com.apple.buildphase.frameworks", "guid": guid, "buildFiles": []}));
    }
    let link = phases.iter_mut().find(|p| p["type"] == "com.apple.buildphase.frameworks").unwrap();
    if !link["buildFiles"].is_array() {
        link["buildFiles"] = serde_json::json!([]);
    }
    let files = link["buildFiles"].as_array_mut().unwrap();
    for bf in moved {
        if !files.iter().any(|f| f["fileReference"] == bf["fileReference"]) {
            files.push(bf);
        }
    }
    true
}

/// A name for a phase the stand-in adds: from the target's first phase's GUID
fn obj_guid(phases: &[serde_json::Value]) -> String {
    phases.first().and_then(|p| p["guid"].as_str()).unwrap_or("phase").to_string()
}

/// Adds a dependency on each package product the target OBJ links and does not depend on; true when it added one
fn link_package_dependencies(obj: &mut serde_json::Value) -> bool {
    let Some(c) = obj.get_mut("contents").and_then(|c| c.as_object_mut()) else { return false };
    let linked: Vec<serde_json::Value> = c.get("buildPhases").and_then(|p| p.as_array()).into_iter().flatten()
        .filter(|p| p["type"] == "com.apple.buildphase.frameworks")
        .flat_map(|p| p["buildFiles"].as_array().into_iter().flatten())
        .filter_map(|bf| {
            let guid = bf["targetReference"].as_str().filter(|g| g.starts_with("PACKAGE-PRODUCT:"))?;
            let mut dep = serde_json::json!({"guid": guid, "name": guid.rsplit('.').next().unwrap_or(guid)});
            if let Some(f) = bf.get("platformFilters") {
                dep["platformFilters"] = f.clone();
            }
            Some(dep)
        })
        .collect();
    if linked.is_empty() {
        return false;
    }
    let deps = c.entry("dependencies").or_insert_with(|| serde_json::json!([]));
    let Some(deps) = deps.as_array_mut() else { return false };
    let mut added = false;
    for dep in linked {
        if !deps.iter().any(|d| d["guid"] == dep["guid"]) {
            deps.push(dep);
            added = true;
        }
    }
    added
}

/// `x86sim tool swbuild-events` (sweetpad's SWEETPAD_SWBUILD): Swift Build's swbuild, its length-prefixed JSON message
/// stream passed through unchanged, each message also written with the time it arrived ("_t") as one JSON line to
/// $X86SIM_SWBUILD_EVENTS. X86SIM_SWBUILD_CONTINUE_AFTER_ERRORS=1: the build request's continueBuildingAfterErrors set
pub fn swbuild_events_main(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    if args.first().is_some_and(|a| a == "--record") {
        return super::package::record(&args[1..]);
    }
    let real = env("X86SIM_SWBUILD_REAL").map(PathBuf::from).unwrap_or_else(|| crate::dev::data_dir("swiftbuild/current/libexec/sweetpad/swbuild"));
    if env("X86SIM_SWBUILD_CONTINUE_AFTER_ERRORS").as_deref() == Some("1") {
        if let Some(req) = args.iter().position(|a| a == "--buildRequestFile").and_then(|i| args.get(i + 1)) {
            if let Some(mut r) = std::fs::read(req).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) {
                if r["continueBuildingAfterErrors"] == false {
                    r["continueBuildingAfterErrors"] = true.into();
                    // through a temporary file: swbuild cannot read a half-written request
                    let tmp = format!("{req}.x86sim-tmp");
                    if std::fs::write(&tmp, r.to_string()).is_ok() {
                        let _ = std::fs::rename(&tmp, req);
                    }
                }
            }
        }
    }
    for pif in args.iter().filter(|a| a.ends_with(".pif.json")) {
        fix_pif(Path::new(pif))?;
    }
    // Apple's tools (codesign's lines, strip, the App Intents processors, intentbuilderc): first on swbuild's PATH;
    // actool by its setting
    let lines = if env("X86SIM_SWBUILD_TOOL_LINES").unwrap_or("1".into()) == "1" { tool_lines_dir().ok() } else { None };
    let actool = lines.as_ref().map(|d| d.join("actool"));
    for flag in ["--buildParametersFile", "--buildRequestFile"] {
        if let Some(f) = args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)) {
            fix_parameters(Path::new(f), actool.as_deref())?;
        }
    }
    let mut cmd = Command::new(&real);
    cmd.args(&args);
    if let Some(d) = lines {
        cmd.env("PATH", std::env::join_paths(std::iter::once(d).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())))?);
    }
    // Xcode's provisioning answers (xcode-provisioning between swbuild and sweetpad's tool)
    if let (Some(sp), true) = (env("SWEETPAD_PROVISIONING"), env("X86SIM_SWBUILD_XCODE_PROVISIONING").unwrap_or("1".into()) == "1") {
        let prov = shim("swiftbuild", "xcode-provisioning")?;
        if Path::new(&sp) != prov {
            cmd.env("X86SIM_PROVISIONING_REAL", sp).env("SWEETPAD_PROVISIONING", &prov);
        }
    }
    let out = env("X86SIM_SWBUILD_EVENTS");
    for k in PER_RUN {
        cmd.env_remove(k);
    }
    let Some(out) = out else {
        let e = cmd.exec();
        anyhow::bail!("{}: {e}", real.display());
    };
    let mut child = cmd.stdout(Stdio::piped()).spawn().with_context(|| real.display().to_string())?;
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(&out)?;
    let mut sink = std::io::stdout().lock();
    let mut r = std::io::BufReader::new(child.stdout.take().unwrap());
    let (mut line, mut expect) = (vec![], false); // (the line after a length line is an event)
    while r.read_until(b'\n', &mut line)? > 0 {
        sink.write_all(&line)?;
        sink.flush()?;
        let s = line.trim_ascii();
        if expect && s.starts_with(b"{") {
            if let Ok(serde_json::Value::Object(mut ev)) = serde_json::from_slice(s) {
                ev.insert("_t".into(), crate::services::now().into());
                writeln!(log, "{}", serde_json::Value::Object(ev))?;
            }
        }
        expect = !s.is_empty() && s.iter().all(u8::is_ascii_digit);
        line.clear();
    }
    let st = child.wait()?;
    use std::os::unix::process::ExitStatusExt;
    Ok(st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0)))
}

// ------------------------------------------------------------------------------------------------ xcode-provisioning

/// sweetpad's answer as Xcode 27.2's provisioning gives it for an ad hoc ("-") simulator build: a test bundle with no
/// entitlements of its own gets no simulated entitlements (no "Write Entitlements-Simulated.plist" / "Process product
/// packaging" / "Generate DER entitlements" tasks); a UI-test runner's are its project's with $(AppIdentifierPrefix)
/// resolved, without the product type's get-task-allow
fn xcode_answer(inp: &plist::Dictionary, mut ans: plist::Dictionary) -> plist::Dictionary {
    let Some(sim) = ans.get("simulatedEntitlements").and_then(Value::as_dictionary).cloned() else { return ans };
    if inp.get("signingCertificateIdentifier").and_then(Value::as_string) != Some("-") {
        return ans;
    }
    let get = |d: &plist::Dictionary, k: &str| d.get(k).and_then(Value::as_string).unwrap_or("").to_string();
    let (prefix, team) = (get(&ans, "appIdentifierPrefix"), get(&ans, "teamIdentifierPrefix"));
    fn resolve(v: &Value, p: &str, t: &str) -> Value {
        match v {
            Value::String(s) => Value::String(s.replace("$(AppIdentifierPrefix)", p).replace("$(TeamIdentifierPrefix)", t)),
            Value::Array(a) => Value::Array(a.iter().map(|x| resolve(x, p, t)).collect()),
            Value::Dictionary(d) => Value::Dictionary(d.iter().map(|(k, x)| (k.clone(), resolve(x, p, t))).collect()),
            v => v.clone(),
        }
    }
    let set = |v: Option<&Value>| match v {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(Value::Dictionary(d)) => !d.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    };
    match get(inp, "productTypeIdentifier").as_str() {
        "com.apple.product-type.bundle.unit-test" if !set(inp.get("supportsEntitlements")) && !set(inp.get("productTypeEntitlements")) && !set(inp.get("projectEntitlements")) => {
            ans.insert("simulatedEntitlements".into(), Value::Dictionary(Default::default()));
        }
        "com.apple.product-type.bundle.ui-testing" => {
            let ent: plist::Dictionary = sim.into_iter().filter(|(k, _)| k != "com.apple.security.get-task-allow").collect();
            ans.insert("simulatedEntitlements".into(), resolve(&Value::Dictionary(ent), &prefix, &team));
        }
        _ => {}
    }
    ans
}

/// `x86sim tool xcode-provisioning` (sweetpad's SWEETPAD_PROVISIONING while the stand-in builds): sweetpad's
/// provisioning tool ($X86SIM_PROVISIONING_REAL) answers, this adjusts it to Xcode's. $X86SIM_PROVISIONING_LOG: each
/// call's arguments, input and both answers as one JSON line
pub fn provisioning_main(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    let Some(real) = env("X86SIM_PROVISIONING_REAL") else {
        eprintln!("xcode-provisioning: no X86SIM_PROVISIONING_REAL");
        return Ok(127);
    };
    let mut data = vec![];
    if unsafe { libc::isatty(0) } == 0 {
        std::io::stdin().read_to_end(&mut data)?;
    }
    let mut child = Command::new(&real).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| real.clone())?;
    let mut si = child.stdin.take().unwrap();
    let feed = data.clone();
    let writer = std::thread::spawn(move || si.write_all(&feed));
    let r = child.wait_with_output()?;
    let _ = writer.join();
    let rc = r.status.code().unwrap_or(1);
    let mut out = r.stdout.clone();
    if rc == 0 && env("X86SIM_PROVISIONING_AS_IS").as_deref() != Some("1") {
        if let (Ok(inp), Ok(ans)) = (plist::from_bytes::<plist::Dictionary>(&data), plist::from_bytes::<plist::Dictionary>(&r.stdout)) {
            out = super::xctestrun::plist_xml(&Value::Dictionary(xcode_answer(&inp, ans)));
        }
    }
    if let Some(log) = env("X86SIM_PROVISIONING_LOG") {
        let t = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let line = serde_json::json!({"argv": args, "stdin": t(&data), "sweetpad": t(&r.stdout), "stdout": t(&out), "stderr": t(&r.stderr), "rc": rc});
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
        writeln!(f, "{line}")?;
    }
    std::io::stdout().write_all(&out)?;
    std::io::stderr().write_all(&r.stderr)?;
    Ok(rc)
}

// ------------------------------------------------------------------------------------------------ ld

const PLATFORM: [(&str, &str); 9] = [
    ("-ios_simulator_version_min", "ios-simulator"),
    ("-iphoneos_version_min", "ios"),
    ("-macosx_version_min", "macos"),
    ("-tvos_simulator_version_min", "tvos-simulator"),
    ("-tvos_version_min", "tvos"),
    ("-watchos_simulator_version_min", "watchos-simulator"),
    ("-watchos_version_min", "watchos"),
    ("-xros_simulator_version_min", "xros-simulator"),
    ("-xros_version_min", "xros"),
];

/// A Mach-O link: ld64's arguments (also in a response file); anything else (GNU ld's, a Linux host link: SwiftPM
/// linking a package manifest) is the system ld's
pub fn darwin_link(args: &[String]) -> bool {
    let darwin = |a: &str| matches!(a, "-arch" | "-platform_version" | "-dylib" | "-syslibroot" | "-dynamic") || PLATFORM.iter().any(|p| p.0 == a);
    args.iter().any(|a| {
        darwin(a) || a.strip_prefix('@').and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|t| t.split_whitespace().any(|w| darwin(w.trim_matches(['"', '\'']))))
    })
}

/// The system ld, for a host link
pub fn host_ld(args: &[String]) -> Result<i32> {
    let e = Command::new("/usr/bin/ld").arg0("ld").args(args).exec();
    anyhow::bail!("/usr/bin/ld: {e}")
}

/// `x86sim tool ld@swiftbuild`: ld for clang links that name no linker (-fuse-ld): a Darwin link goes to the SDK
/// bundle's ld64.lld, anything else to the system ld. Swift Build makes the stub binary of an embedded static
/// framework that way (clang -dynamiclib with no -mlinker-version), so clang passes the old -<os>_version_min flags,
/// which ld64.lld does not take: they become -platform_version
pub fn ld_main(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    if !darwin_link(&args) {
        return host_ld(&args);
    }
    let mut out = vec![];
    let mut have_pv = args.iter().any(|a| a == "-platform_version");
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let (Some((_, plat)), true) = (PLATFORM.iter().find(|p| p.0 == a), i + 1 < args.len()) {
            if !have_pv {
                let mut ver = args[i + 1].clone();
                // a version the stub got from a static archive (no LC_BUILD_VERSION): keep it loadable
                if ver.split('.').next().and_then(|m| m.parse::<u64>().ok()).unwrap_or(0) > 50 {
                    ver = "15.0".into();
                }
                out.extend(["-platform_version".to_string(), plat.to_string(), ver.clone(), ver]);
                have_pv = true;
            }
            i += 2;
            continue;
        }
        if a == "-sdk_version" && i + 1 < args.len() {
            i += 2;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    let bundle = env("DARWIN_SDK_BUNDLE").or_else(|| env("SWEETPAD_DARWIN_SDK")).map(PathBuf::from).unwrap_or_else(|| crate::dev::home().join(".config/swiftpm/swift-sdks/darwin.artifactbundle"));
    let lld = bundle.join("toolset/bin/ld64.lld");
    let e = Command::new(&lld).arg0("ld64.lld").args(&out).exec();
    anyhow::bail!("{}: {e}", lld.display())
}

// ------------------------------------------------------------------------------------------------ Apple's tool lines

const LINKER_SIGNED: u32 = 0x20000;

/// The next program of this name on PATH after the tool lines' own dir
fn real_tool(name: &str, here: &Path) -> Option<PathBuf> {
    let here = std::fs::canonicalize(here).ok();
    let me = here.as_ref().map(|h| h.join(name));
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|d| !d.as_os_str().is_empty() && std::fs::canonicalize(d).ok() != here)
        .map(|d| d.join(name))
        .find(|p| crate::dev::xcrun::command_v(&p.to_string_lossy()).is_some() && std::fs::canonicalize(p).ok() != me)
}

/// LC_ATOM_INFO, which llvm-strip cannot read (prebuilt frameworks from recent Xcode carry it)
const LC_ATOM_INFO: u32 = 0x36;

/// IMAGE (thin or fat Mach-O) without its LC_ATOM_INFO load commands; None when it has none
fn without_atom_info(image: &[u8]) -> Option<Vec<u8>> {
    let mut out = image.to_vec();
    let slices: Vec<(usize, usize)> = match crate::macho::Fat::parse(image) {
        Some(f) => f.archs().map(|a| (a.offset as usize, a.size as usize)).filter(|(o, n)| o + n <= image.len()).collect(),
        None => vec![(0, image.len())],
    };
    let mut changed = false;
    for (off, size) in slices {
        let m = &mut out[off..off + size];
        let r = |o: usize| crate::macho::le32(m, o).unwrap_or(0);
        if m.len() < 32 || r(0) != MH_MAGIC_64 {
            continue;
        }
        let (mut ncmds, mut sizeofcmds) = (r(16), r(20) as usize);
        let (mut at, end) = (32usize, 32 + sizeofcmds);
        while at + 8 <= end.min(m.len()) {
            let r = |o: usize| crate::macho::le32(m, o).unwrap_or(0);
            let (cmd, cmdsize) = (r(at), r(at + 4) as usize);
            if cmdsize == 0 || at + cmdsize > end {
                break;
            }
            if cmd == LC_ATOM_INFO {
                // the later load commands move up; the freed tail is zeroed
                m.copy_within(at + cmdsize..32 + sizeofcmds, at);
                sizeofcmds -= cmdsize;
                m[32 + sizeofcmds..32 + sizeofcmds + cmdsize].fill(0);
                ncmds -= 1;
                m[16..20].copy_from_slice(&ncmds.to_le_bytes());
                m[20..24].copy_from_slice(&(sizeofcmds as u32).to_le_bytes());
                changed = true;
                continue;
            }
            at += cmdsize;
        }
    }
    changed.then_some(out)
}

/// `x86sim tool strip@lines` (Swift Build's strip, first on its PATH): `-no_atom_info` drops LC_ATOM_INFO as Apple's
/// strip does, here before sweetpad's strip (the next one on PATH; llvm-strip refuses that load command) runs on a
/// copy without it
pub fn strip_lines(argv: Vec<OsString>) -> Result<i32> {
    let mut args = strings(argv);
    let here = tools::dirs(Place::Shims("apple-tool-lines"))[0].clone();
    let Some(exe) = real_tool("strip", &here) else {
        eprintln!("strip: no strip on PATH after {}", here.display());
        return Ok(127);
    };
    let mut tmp = None;
    if args.iter().any(|a| a == "-no_atom_info") {
        // the image: the last argument that is no option and not -o's value
        let mut prev = "";
        let mut input = None;
        for (i, a) in args.iter().enumerate() {
            if prev != "-o" && !a.starts_with('-') {
                input = Some(i);
            }
            prev = a;
        }
        if let Some(i) = input {
            if let Some(stripped) = std::fs::read(&args[i]).ok().and_then(|b| without_atom_info(&b)) {
                let t = std::env::temp_dir().join(format!("x86sim-strip-{}", std::process::id()));
                std::fs::write(&t, stripped)?;
                // (the output takes the copy's mode)
                std::fs::set_permissions(&t, std::fs::metadata(&args[i])?.permissions())?;
                if !args.iter().any(|a| a == "-o") {
                    args.extend(["-o".into(), args[i].clone()]);
                }
                args[i] = t.display().to_string();
                tmp = Some(t);
            }
        }
    }
    let rc = Command::new(&exe).args(&args).status()?.code().unwrap_or(1);
    if let Some(t) = tmp {
        let _ = std::fs::remove_file(t);
    }
    Ok(rc)
}

fn log_line(tool: &str, msg: &str) {
    let now = crate::services::now();
    // SAFETY: plain syscall
    let tid = unsafe { libc::syscall(libc::SYS_gettid) };
    eprintln!("{} {tool}[{}:{tid}] {msg}", crate::xctest::local_ms(now), std::process::id());
}

/// The Mach-O a code path names: the file, or a bundle's main executable
fn executable(path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return path.is_file().then(|| path.to_path_buf());
    }
    for info in [path.join("Info.plist"), path.join("Contents/Info.plist")] {
        let Some(exe) = plist::from_file::<_, plist::Dictionary>(&info).ok().and_then(|d| d.get("CFBundleExecutable")?.as_string().map(String::from)) else { continue };
        if let Some(p) = [path.join(&exe), path.join("Contents/MacOS").join(&exe)].into_iter().find(|p| p.is_file()) {
            return Some(p);
        }
    }
    None
}

/// The CodeDirectory flags of a Mach-O's signature (its first slice), None when it has none
fn signature_flags(path: &Path) -> Option<u32> {
    let d = std::fs::read(path).ok()?;
    let be = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let off = if Fat::parse(&d).is_some() { be(16)? as usize } else { 0 };
    let img = d.get(off..)?;
    if le32(img, 0)? != MH_MAGIC_64 {
        return None;
    }
    // a walk cut short finds no signature
    for c in LoadCommands::new(img)? {
        if c.cmd == 0x1d {
            let sig = off + le32(img, c.off + 8)? as usize;
            if be(sig)? != 0xfade0cc0 {
                return None;
            }
            for i in 0..be(sig + 8)? as usize {
                let boff = be(sig + 12 + 8 * i + 4)? as usize;
                if be(sig + boff)? == 0xfade0c02 {
                    return be(sig + boff + 12);
                }
            }
            return None;
        }
    }
    None
}

/// `x86sim tool codesign@lines`: sweetpad's codesign (the next one on PATH) with the line Apple's prints for code
/// signed by other than the linker ("<path>: replacing existing signature"), as Xcode 27.2's build log shows it
pub fn codesign_lines(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    let here = tools::dirs(Place::Shims("apple-tool-lines"))[0].clone();
    let Some(exe) = real_tool("codesign", &here) else {
        eprintln!("codesign: no codesign on PATH after {}", here.display());
        return Ok(127);
    };
    let mut after = vec![];
    if args.iter().any(|a| a == "--sign" || a == "-s") {
        for a in args.iter().filter(|a| !a.starts_with('-') && Path::new(a).exists()) {
            if executable(Path::new(a)).and_then(|m| signature_flags(&m)).is_some_and(|f| f & LINKER_SIGNED == 0) {
                after.push(format!("{a}: replacing existing signature"));
            }
        }
    }
    // --deep (a target's OTHER_CODE_SIGN_FLAGS: Home Assistant's frameworks), which sweetpad's codesign does not take:
    // the nested code first, innermost first, with the same options but the entitlements (the outer code's), then the
    // code named
    let (nested, args) = deep(&args);
    // a bundle is signed once its content is final: what a Mac's disk would have made one entry by now is made one
    if args.iter().any(|a| a == "--sign" || a == "-s") {
        for code in nested.iter().map(|(c, _)| c.clone()).chain(args.iter().filter(|a| !a.starts_with('-')).map(PathBuf::from)) {
            if code.is_dir() && !code.is_symlink() {
                merge_case_twins(&code);
            }
        }
    }
    for (code, opts) in nested {
        let rc = Command::new(&exe).args(&opts).arg(&code).status()?.code().unwrap_or(1);
        if rc != 0 {
            return Ok(rc);
        }
    }
    let rc = Command::new(&exe).args(&args).status()?.code().unwrap_or(1);
    if rc == 0 {
        after.iter().for_each(|l| eprintln!("{l}"));
    }
    Ok(rc)
}

/// Entries of DIR (and below) whose names differ only in case made one, as a Mac's case-insensitive disk has them:
/// there a build's second "zh-Hant.lproj" (a string catalog's) is written into the first "zh-hant.lproj" (copied from
/// a target's sources), here they were two folders, and an install's copy into the simulator stopped at the second
/// ("File exists"). The entry made first keeps its name (on a Mac the later writes go into it), folders merge, and of
/// two files the one written last is kept, as the later write replaced the content. Nested code (a bundle with its own
/// signature) is left alone: it was signed, its twins made one, before the bundle around it
fn merge_case_twins(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut groups: std::collections::BTreeMap<String, Vec<PathBuf>> = Default::default();
    for e in rd.flatten() {
        groups.entry(e.file_name().to_string_lossy().to_lowercase()).or_default().push(e.path());
    }
    let born = |p: &Path| p.symlink_metadata().and_then(|m| m.created().or_else(|_| m.modified())).ok();
    let written = |p: &Path| p.symlink_metadata().and_then(|m| m.modified()).ok();
    for (_, mut twins) in groups {
        twins.sort_by_key(|p| (born(p), p.clone()));
        let keep = twins.remove(0);
        for t in twins {
            let (kd, td) = (keep.is_dir() && !keep.is_symlink(), t.is_dir() && !t.is_symlink());
            if kd && td {
                merge_into(&t, &keep);
            } else if !kd && !td {
                if written(&t) > written(&keep) {
                    let _ = std::fs::rename(&t, &keep);
                } else {
                    let _ = std::fs::remove_file(&t);
                }
            }
        }
        if keep.is_dir() && !keep.is_symlink() && !keep.join("_CodeSignature").is_dir() {
            merge_case_twins(&keep);
        }
    }
}

/// FROM's entries moved into the folder INTO (the same name in both: folders merged, the file written last kept),
/// FROM removed. Names that differ in case land side by side: merge_case_twins makes them one after
fn merge_into(from: &Path, into: &Path) {
    let written = |p: &Path| p.symlink_metadata().and_then(|m| m.modified()).ok();
    for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let (src, to) = (e.path(), into.join(e.file_name()));
        if to.symlink_metadata().is_err() {
            let _ = std::fs::rename(&src, &to);
        } else if src.is_dir() && !src.is_symlink() && to.is_dir() && !to.is_symlink() {
            merge_into(&src, &to);
        } else if written(&src) > written(&to) {
            let _ = std::fs::remove_dir_all(&to).or_else(|_| std::fs::remove_file(&to));
            let _ = std::fs::rename(&src, &to);
        }
    }
    let _ = std::fs::remove_dir_all(from);
}

/// codesign's arguments without --deep, and with --deep the nested code of each bundle named, innermost first, each
/// with the options to sign it with
fn deep(args: &[String]) -> (Vec<(PathBuf, Vec<String>)>, Vec<String>) {
    if !args.iter().any(|a| a == "--deep") {
        return (vec![], args.to_vec());
    }
    let args: Vec<String> = args.iter().filter(|a| *a != "--deep").cloned().collect();
    // codesign's options that take the next argument as their value
    const VALUED: &[&str] = &["-s", "--sign", "-i", "--identifier", "-r", "--requirements", "--entitlements", "-o", "--options", "--prefix",
        "--keychain", "--timestamp-url", "--digest-algorithm", "--preserve-metadata", "--team-identifier", "--file-list", "--detached", "-D", "--bundle-version"];
    let (mut opts, mut codes) = (vec![], vec![]);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.starts_with('-') {
            let v = VALUED.contains(&a.as_str()).then(|| it.next()).flatten();
            if a != "--entitlements" && !a.starts_with("--entitlements=") {
                opts.push(a.clone());
                opts.extend(v.cloned());
            }
        } else {
            codes.push(PathBuf::from(a));
        }
    }
    let nested = codes.iter().flat_map(|c| nested_code(c)).map(|c| (c, opts.clone())).collect();
    (nested, args)
}

/// The code nested in a bundle, as codesign --deep finds it: bundles in its Frameworks, PlugIns, Extensions, Watch,
/// XPCServices and AppClips folders (Contents/ for macOS) and dylibs in Frameworks, each bundle's own nested code
/// before it
fn nested_code(bundle: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for base in [bundle.to_path_buf(), bundle.join("Contents")] {
        for dir in ["Frameworks", "PlugIns", "Extensions", "Watch", "XPCServices", "AppClips"] {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(base.join(dir)).into_iter().flatten().flatten().map(|e| e.path()).collect();
            entries.sort();
            for e in entries {
                let ext = e.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                if e.is_dir() && !e.is_symlink() && ["framework", "appex", "app", "xpc", "bundle"].contains(&ext.as_str()) {
                    v.extend(nested_code(&e));
                    v.push(e);
                } else if dir == "Frameworks" && ext == "dylib" && e.is_file() {
                    v.push(e);
                }
            }
        }
    }
    v
}

/// Xcode's options for Apple's App Intents processors: each value of a repeatable --NAME, and whether a flag is given
struct XcodeOpts(Vec<String>);

impl XcodeOpts {
    fn all(&self, name: &str) -> Vec<PathBuf> {
        self.0.windows(2).filter(|w| w[0] == name).map(|w| PathBuf::from(&w[1])).collect()
    }
    fn one(&self, name: &str) -> Option<PathBuf> {
        self.all(name).pop()
    }
    fn text(&self, name: &str) -> String {
        self.one(name).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }
    fn has(&self, flag: &str) -> bool {
        self.0.iter().any(|a| a == flag)
    }
}

/// `x86sim tool appintentsmetadataprocessor`: Apple's processor as Swift Build runs it, on x86Sim's own extraction
/// ([`crate::dev::ship::appintents`]): Metadata.appintents in --output, ExtractedAppShortcutsMetadata.stringsdata in
/// the last --stringsdata-file, Apple's log lines
pub fn metadata_main(argv: Vec<OsString>) -> Result<i32> {
    use crate::dev::ship::appintents::{self as ai, Extraction};
    const TOOL: &str = "appintentsmetadataprocessor";
    let x = XcodeOpts(strings(argv));
    log_line(TOOL, "Starting App Intents metadata extraction");
    let o = ai::Opts {
        module_name: x.text("--module-name"),
        bundle_identifier: x.text("--bundle-identifier"),
        output: x.one("--output").unwrap_or_default(),
        lists: x.all("--swift-const-vals-list"),
        binary_file: x.one("--binary-file"),
        force: x.has("--force"),
        sdk_root: x.one("--sdk-root"),
        xcode_version: x.text("--xcode-version"),
        platform_family: x.text("--platform-family"),
        ..Default::default()
    };
    let found = match ai::extract(&o) {
        Err(e) => {
            eprintln!("error: {TOOL}: {e:#}");
            return Ok(1);
        }
        Ok(Extraction::Skipped) => {
            log_line(TOOL, ai::SKIPPED);
            None
        }
        Ok(Extraction::Empty) => {
            log_line(TOOL, ai::EMPTY);
            None
        }
        Ok(Extraction::Found(data, at)) => {
            log_line(TOOL, "Writing Metadata.appintents");
            let root = o.output.join("Metadata.appintents");
            ai::write_metadata(&root, &data, &o.xcode_version)?;
            log_line(TOOL, &format!("Metadata root: {}", root.display()));
            Some((data, at))
        }
    };
    // (one file for all architectures: Xcode writes the last one's)
    if let Some(sd) = x.one("--stringsdata-file") {
        let (data, at) = found.as_ref().map(|(d, a)| (Some(d), a.as_ref())).unwrap_or_default();
        std::fs::create_dir_all(sd.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(&sd, ai::stringsdata(data, at)?)?;
    }
    Ok(0)
}

/// `x86sim tool appintentsnltrainingprocessor`: Apple's App Shortcuts training as Swift Build runs it, on x86Sim's own
/// ([`crate::dev::ship::appintents::train`], with Xcode's SiriSSUKitModel resources): root.ssu.yaml in --temp-dir-path
/// and Metadata.appintents, an NLU archive per locale, Apple's log lines and archive progress
pub fn nltraining_main(argv: Vec<OsString>) -> Result<i32> {
    use crate::dev::ship::appintents as ai;
    const TOOL: &str = "appintentsnltrainingprocessor";
    let x = XcodeOpts(strings(argv));
    log_line(TOOL, "Parsing options for appintentsnltrainingprocessor");
    log_line(TOOL, "Starting AppIntents SSU YAML Generation");
    let product = x.one("--product-path").unwrap_or_default();
    let metadata = x.one("--extracted-metadata-path").unwrap_or_else(|| product.join("Metadata.appintents"));
    let data: Option<serde_json::Value> = std::fs::read(metadata.join("extract.actionsdata")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let (temp, info, res) = (x.one("--temp-dir-path"), x.one("--infoplist-path").unwrap_or_else(|| product.join("Info.plist")), crate::dev::setup::sdk::ssu_resources());
    let t = ai::Training {
        product: &product,
        metadata: &metadata,
        temp_dir: temp.as_deref(),
        bundle_id: &x.text("--bundle-id"),
        info_plist: &info,
        ssu_resources: res.as_deref(),
        timestamp: None,
    };
    let r = match data.map(|d| ai::train(&t, &d)).transpose() {
        Err(e) => {
            eprintln!("error: {TOOL}: {e:#}");
            return Ok(1);
        }
        Ok(r) => r.flatten(),
    };
    let Some(r) = r else {
        log_line(TOOL, "No AppShortcuts found - Skipping.");
        return Ok(0);
    };
    r.log.iter().for_each(|l| log_line(TOOL, l));
    // the archiving progress bar, as it reaches a log: carriage returns, then the archives made
    let n = r.archives.len();
    if n == 0 {
        // no locale at all (no .lproj, no CFBundleDevelopmentRegion): Xcode 27.2's tool keeps root.ssu.yaml (with empty
        // training corpuses), archives nothing, says so and still succeeds
        std::io::stdout().write_all(b"Archiving all locales.\n")?;
        log_line(TOOL, "error: Could not archive SSU artifacts. Check build log.");
        return Ok(0);
    }
    let bar = |i: usize| format!("\r[{}{}] {}% ", "\u{1f062}".repeat(60 * i / n), "-".repeat(60 - 60 * i / n), 100 * i / n);
    let mut out = String::from("Archiving all locales.\n");
    for (i, (l, _, _)) in r.archives.iter().enumerate() {
        out += &format!("{}archiving {l}{}archived {l}", bar(i), bar(i + 1));
    }
    out += &format!("{}archived {n} locales", bar(n));
    for (_, dir, v) in &r.archives {
        out += &format!("{}\n{}\n", dir.display(), v.display());
    }
    std::io::stdout().write_all(out.as_bytes())?;
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ xcode-select

/// The Developer dir `xcode-select -p` answers (made on its first call)
pub fn developer_dir() -> PathBuf {
    crate::dev::xdg("XDG_CACHE_HOME", ".cache").join("omarchy-apple-dev/Developer")
}

/// `x86sim tool xcode-select`: for build scripts that ask where Xcode is (-p) and then use $DEVELOPER_DIR/usr/bin/
/// xcodebuild or $DEVELOPER_DIR/Platforms/...: a Developer dir of the Darwin SDK bundle's Platforms and Toolchains and
/// the xcodebuild / xcode-select wrappers, in ~/.cache/omarchy-apple-dev/Developer. $DEVELOPER_DIR wins when it has a
/// usr/bin/xcodebuild, as on a Mac
pub fn xcode_select_main(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    match args.first().map(String::as_str).unwrap_or("") {
        "-p" | "--print-path" | "-print-path" => {
            if let Some(d) = env("DEVELOPER_DIR").filter(|d| crate::dev::xcrun::command_v(&format!("{d}/usr/bin/xcodebuild")).is_some()) {
                println!("{d}");
                return Ok(0);
            }
            let b = env("SWEETPAD_DARWIN_SDK")
                .or_else(|| env("DARWIN_SDK_BUNDLE"))
                .map(PathBuf::from)
                .unwrap_or_else(|| crate::dev::xdg("XDG_CONFIG_HOME", ".config").join("swiftpm/swift-sdks/darwin.artifactbundle"));
            let d = developer_dir();
            std::fs::create_dir_all(d.join("usr/bin"))?;
            for (src, dst) in [(b.join("Developer/Platforms"), d.join("Platforms")), (b.join("Developer/Toolchains"), d.join("Toolchains"))] {
                let _ = std::fs::remove_file(&dst);
                std::os::unix::fs::symlink(src, dst)?;
            }
            for t in ["xcodebuild", "xcode-select"] {
                tools::write_wrapper(&d.join("usr/bin"), t)?;
            }
            println!("{}", d.display());
        }
        "-v" | "--version" | "-version" => println!("xcode-select version 2409 (Linux)"),
        "-h" | "--help" | "" => println!("usage: xcode-select -p | --version (Linux: Xcode is the darwin SDK bundle)"),
        x => {
            eprintln!("xcode-select: {x} is not supported on Linux (Xcode is the darwin SDK bundle)");
            return Ok(1);
        }
    }
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ fastlane

/// `x86sim tool fastlane`: the fastlane next on PATH (gem install fastlane), with tools/dev/fastlane/linux.rb loaded so
/// it takes the stand-in as its Xcode. With Bundler: RUBYOPT="-r<x86Sim>/tools/dev/fastlane/linux.rb" bundle exec
/// fastlane ... (and x86Sim's dev bin dir first on PATH)
pub fn fastlane_main(argv: Vec<OsString>) -> Result<i32> {
    let rb = crate::dev::assets().join("fastlane/linux.rb");
    let opt = format!("-r{}{}", rb.display(), env("RUBYOPT").map(|o| format!(" {o}")).unwrap_or_default());
    let bin = tools::dirs(Place::Bin)[0].clone();
    for t in ["xcodebuild", "xcrun", "xcode-select", "fastlane"] {
        tools::write_wrapper(&bin, t)?;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    // (the real one: not a wrapper of this tool, in x86Sim's bin dir or a test's own)
    let wrapper = |p: &Path| std::fs::read_to_string(p).is_ok_and(|s| s.starts_with("#!/bin/sh\nexec ") && s.trim_end().ends_with(" tool fastlane \"$@\""));
    let fl = std::env::split_paths(&path).map(|d| d.join("fastlane")).find(|p| crate::dev::xcrun::command_v(&p.to_string_lossy()).is_some() && !wrapper(p));
    let Some(fl) = fl else {
        eprintln!("fastlane: not installed (gem install fastlane)");
        return Ok(127);
    };
    let new_path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)))?;
    let e = Command::new(&fl).args(&argv).env("RUBYOPT", opt).env("PATH", new_path).env("FASTLANE_SKIP_UPDATE_CHECK", env("FASTLANE_SKIP_UPDATE_CHECK").unwrap_or("1".into())).exec();
    anyhow::bail!("{}: {e}", fl.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_twins_made_one_as_on_a_mac() {
        let d = std::env::temp_dir().join(format!("x86sim-twins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), s).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        // made first: the widget's zh-hant.lproj, then the catalog's zh-Hant.lproj (a later write of the same file)
        w("A.app/zh-hant.lproj/Intents.strings", "intents");
        w("A.app/zh-hant.lproj/Same.strings", "old");
        w("A.app/zh-Hant.lproj/Localizable.strings", "loc");
        w("A.app/zh-Hant.lproj/Same.strings", "new");
        w("A.app/Readme.txt", "first");
        w("A.app/README.txt", "second");
        // nested code, signed already: left as it is
        w("A.app/PlugIns/W.appex/_CodeSignature/CodeResources", "");
        w("A.app/PlugIns/W.appex/x.lproj/a", "1");
        w("A.app/PlugIns/W.appex/X.lproj/b", "2");
        merge_case_twins(&d.join("A.app"));
        let mut names: Vec<String> = walk(&d.join("A.app"));
        names.sort();
        assert_eq!(
            names,
            [
                "PlugIns/W.appex/X.lproj/b",
                "PlugIns/W.appex/_CodeSignature/CodeResources",
                "PlugIns/W.appex/x.lproj/a",
                "Readme.txt",
                "zh-hant.lproj/Intents.strings",
                "zh-hant.lproj/Localizable.strings",
                "zh-hant.lproj/Same.strings"
            ]
        );
        assert_eq!(std::fs::read_to_string(d.join("A.app/zh-hant.lproj/Same.strings")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(d.join("A.app/Readme.txt")).unwrap(), "second");
        std::fs::remove_dir_all(&d).unwrap();

        fn walk(root: &Path) -> Vec<String> {
            let mut v = vec![];
            for e in std::fs::read_dir(root).unwrap().flatten() {
                if e.path().is_dir() {
                    v.extend(walk(&e.path()).into_iter().map(|s| format!("{}/{s}", e.file_name().to_string_lossy())));
                } else {
                    v.push(e.file_name().to_string_lossy().into_owned());
                }
            }
            v
        }
    }

    #[test]
    fn provisioning_like_xcode() {
        let d = |kv: &[(&str, Value)]| kv.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<plist::Dictionary>();
        let sim = Value::Dictionary(d(&[("application-identifier", "$(AppIdentifierPrefix)com.x".into()), ("com.apple.security.get-task-allow", true.into())]));
        let ans = d(&[("simulatedEntitlements", sim), ("appIdentifierPrefix", "T.".into())]);
        let ui = xcode_answer(&d(&[("signingCertificateIdentifier", "-".into()), ("productTypeIdentifier", "com.apple.product-type.bundle.ui-testing".into())]), ans.clone());
        assert_eq!(ui["simulatedEntitlements"], Value::Dictionary(d(&[("application-identifier", "T.com.x".into())])));
        let unit = xcode_answer(&d(&[("signingCertificateIdentifier", "-".into()), ("productTypeIdentifier", "com.apple.product-type.bundle.unit-test".into())]), ans.clone());
        assert_eq!(unit["simulatedEntitlements"], Value::Dictionary(Default::default()));
        let signed = xcode_answer(&d(&[("signingCertificateIdentifier", "ABC".into())]), ans.clone());
        assert_eq!(signed, ans);
    }

    #[test]
    fn deep_signs_nested_code_first() {
        let t = std::env::temp_dir().join(format!("x86sim-deep-{}", std::process::id()));
        let app = t.join("A.app");
        for d in ["Frameworks/F.framework/Frameworks/G.framework", "PlugIns/W.appex", "Watch/X.app/PlugIns/Y.appex"] {
            std::fs::create_dir_all(app.join(d)).unwrap();
        }
        std::fs::write(app.join("Frameworks/libz.dylib"), "").unwrap();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let a = app.display().to_string();
        let (nested, rest) = deep(&s(&["--force", "--sign", "-", "--entitlements", "/e.xcent", "--deep", "--timestamp=none", &a]));
        assert_eq!(rest, s(&["--force", "--sign", "-", "--entitlements", "/e.xcent", "--timestamp=none", &a]));
        let rel: Vec<String> = nested.iter().map(|(c, _)| c.strip_prefix(&app).unwrap().display().to_string()).collect();
        assert_eq!(rel, ["Frameworks/F.framework/Frameworks/G.framework", "Frameworks/F.framework", "Frameworks/libz.dylib", "PlugIns/W.appex", "Watch/X.app/PlugIns/Y.appex", "Watch/X.app"]);
        // the nested code gets the options, not the outer code's entitlements
        assert_eq!(nested[0].1, s(&["--force", "--sign", "-", "--timestamp=none"]));
        assert_eq!(deep(&s(&["-s", "-", &a])), (vec![], s(&["-s", "-", &a])));
        std::fs::remove_dir_all(&t).unwrap();
    }
}

#[cfg(test)]
mod model_codegen_tests {
    #[test]
    fn model_build_files_get_project_codegen() {
        let d = std::env::temp_dir().join(format!("x86sim-pif-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let pif = d.join("workspace.pif.json");
        let doc = serde_json::json!([
            {"type": "project", "signature": "PROJECT@v11_hash=p0", "contents": {"targets": ["TARGET@v11_hash=t0"], "groupTree": {"children": [
                {"fileType": "file.mlmodel", "guid": "m", "type": "file"},
                {"fileType": "sourcecode.swift", "guid": "s", "type": "file"},
                {"fileType": "file.mlmodel", "guid": "n", "type": "file"}]}}},
            {"type": "target", "signature": "TARGET@v11_hash=t0", "contents": {"buildPhases": [
                {"type": "com.apple.buildphase.sources", "buildFiles": [
                    {"fileReference": "m", "guid": "1"}, {"fileReference": "s", "guid": "2"},
                    {"fileReference": "n", "guid": "3", "intentsCodegenVisibility": "no_codegen"}]},
                {"type": "com.apple.buildphase.resources", "buildFiles": [{"fileReference": "m", "guid": "4"}]}]}}
        ]);
        std::fs::write(&pif, doc.to_string()).unwrap();
        super::fix_pif(&pif).unwrap();
        let out: serde_json::Value = serde_json::from_slice(&std::fs::read(&pif).unwrap()).unwrap();
        let files = &out[1]["contents"]["buildPhases"][0]["buildFiles"];
        assert_eq!(files[0]["intentsCodegenVisibility"], "project");
        assert!(files[1].get("intentsCodegenVisibility").is_none());
        assert_eq!(files[2]["intentsCodegenVisibility"], "no_codegen");
        assert!(out[1]["contents"]["buildPhases"][1]["buildFiles"][0].get("intentsCodegenVisibility").is_none());
        // the target's new signature, listed by its project, whose own signature changed with it
        let t = out[1]["signature"].as_str().unwrap();
        assert!(t.starts_with("TARGET@v11_hash=") && t != "TARGET@v11_hash=t0");
        assert_eq!(out[0]["contents"]["targets"][0], t);
        assert_ne!(out[0]["signature"], "PROJECT@v11_hash=p0");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod fix_parameters_tests {
    #[test]
    fn toolset_paths_quoted_actool_set() {
        let d = std::env::temp_dir().join(format!("x86sim-toolsets-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("build-parameters.json");
        let doc = serde_json::json!({"overrides": {"commandLine": {"table": {
            "SWIFT_SDK_TOOLSETS[sdk=iphonesimulator*]": "/dd/Backyard Birds-x/toolset.json",
            "SWIFT_SDK_TOOLSETS[sdk=iphoneos*]": "/dd/plain/toolset.json",
            "CHMOD": "/dd/Backyard Birds-x/chmod",
            "ASSETCATALOG_EXEC": "/dd/Tools/1/actool"}}}});
        std::fs::write(&f, doc.to_string()).unwrap();
        super::fix_parameters(&f, Some(std::path::Path::new("/shims/apple-tool-lines/actool"))).unwrap();
        let out: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        let t = &out["overrides"]["commandLine"]["table"];
        assert_eq!(t["ASSETCATALOG_EXEC"], "/shims/apple-tool-lines/actool");
        assert_eq!(t["SWIFT_SDK_TOOLSETS[sdk=iphonesimulator*]"], "\"/dd/Backyard Birds-x/toolset.json\"");
        assert_eq!(t["SWIFT_SDK_TOOLSETS[sdk=iphoneos*]"], "/dd/plain/toolset.json");
        assert_eq!(t["CHMOD"], "/dd/Backyard Birds-x/chmod");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod strings_encoding_tests {
    #[test]
    fn bom_strings_files_get_their_encoding() {
        let d = std::env::temp_dir().join(format!("x86sim-pifstr-{}", std::process::id()));
        for (l, b) in [("th", &[0xff, 0xfe, b'"', 0][..]), ("en", &b"\"a\" = \"b\";"[..]), ("ja", &[0xfe, 0xff, 0, b'"'][..])] {
            std::fs::create_dir_all(d.join(format!("Translations/{l}.lproj"))).unwrap();
            std::fs::write(d.join(format!("Translations/{l}.lproj/Localizable.strings")), b).unwrap();
        }
        let file = |l: &str| serde_json::json!({"type": "file", "fileType": "text.plist.strings", "sourceTree": "<group>", "path": format!("{l}.lproj/Localizable.strings")});
        let doc = serde_json::json!([
            {"type": "workspace", "signature": "WORKSPACE@v11_hash=w0", "contents": {"projects": ["PROJECT@v11_hash=p0", "PROJECT@v11_hash=k0"]}},
            {"type": "project", "signature": "PROJECT@v11_hash=k0", "contents": {"path": "/src/Lib/Package.swift", "targets": []}},
            {"type": "project", "signature": "PROJECT@v11_hash=p0", "contents": {"projectDirectory": d, "targets": [], "groupTree": {
                "type": "group", "sourceTree": "<group>", "path": "", "children": [{"type": "group", "sourceTree": "<group>", "path": "Translations", "children": [
                    {"type": "variantGroup", "sourceTree": "<group>", "path": "", "children": [file("th"), file("en"), file("ja")]}]}]}}}
        ]);
        let pif = d.join("workspace.pif.json");
        std::fs::write(&pif, doc.to_string()).unwrap();
        super::fix_pif(&pif).unwrap();
        let out: serde_json::Value = serde_json::from_slice(&std::fs::read(&pif).unwrap()).unwrap();
        // the package project is one, under a new signature
        assert_eq!(out[1]["contents"]["isPackage"], "true");
        assert_eq!(out[0]["contents"]["projects"][1], out[1]["signature"]);
        let out = serde_json::Value::Array(vec![out[0].clone(), out[2].clone()]);
        let files = &out[1]["contents"]["groupTree"]["children"][0]["children"][0]["children"];
        assert_eq!(files[0]["fileTextEncoding"], "utf-16");
        assert!(files[1].get("fileTextEncoding").is_none());
        assert_eq!(files[2]["fileTextEncoding"], "utf-16");
        // the project changed: a new signature, and the workspace lists it
        assert_ne!(out[1]["signature"], "PROJECT@v11_hash=p0");
        assert_eq!(out[0]["contents"]["projects"][0], out[1]["signature"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod package_product_tests {
    #[test]
    fn package_products_named_and_renames_followed() {
        let d = std::env::temp_dir().join(format!("x86sim-pifpkg-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let conf = |n: &str| serde_json::json!({"name": n, "buildSettings": {"PRODUCT_NAME": "UI"}});
        let doc = serde_json::json!([
            {"type": "workspace", "signature": "WORKSPACE@v11_hash=w0", "contents": {"projects": ["pk"]}},
            {"type": "project", "signature": "pk", "contents": {"path": "/src/UI/Package.swift", "targets": ["t0"]}},
            {"type": "target", "signature": "t0", "contents": {"productTypeIdentifier": "com.apple.product-type.framework",
                "productReference": {"name": "$(WRAPPER_NAME)", "type": "file"}, "buildConfigurations": [conf("Debug"), conf("Release")]}}
        ]);
        let pif = d.join("workspace.pif.json");
        std::fs::write(&pif, doc.to_string()).unwrap();
        super::fix_pif(&pif).unwrap();
        let out: serde_json::Value = serde_json::from_slice(&std::fs::read(&pif).unwrap()).unwrap();
        assert_eq!(out[2]["contents"]["productReference"]["name"], "UI.framework");
        // the project changed twice (a package, then a renamed target): each list names the last signature
        assert_eq!(out[1]["contents"]["targets"][0], out[2]["signature"]);
        assert_eq!(out[0]["contents"]["projects"][0], out[1]["signature"]);
        assert_ne!(out[1]["signature"], "pk");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn linked_package_products_become_dependencies() {
        let bf = |g: &str| serde_json::json!({"guid": format!("bf-{g}"), "targetReference": g});
        let mut t = serde_json::json!({"type": "target", "signature": "t0", "contents": {
            "dependencies": [{"guid": "PACKAGE-PRODUCT:grdb_GRDB.GRDB", "name": "GRDB"}],
            "buildPhases": [{"type": "com.apple.buildphase.frameworks", "buildFiles": [
                bf("PACKAGE-PRODUCT:grdb_GRDB.GRDB"), bf("PACKAGE-PRODUCT:cocoalumberjack_CocoaLumberjack.CocoaLumberjack"),
                bf("0c2d-own-framework-target"),
                {"guid": "bf-w", "targetReference": "PACKAGE-PRODUCT:webp_libwebp.libwebp", "platformFilters": [{"platform": "ios"}]}]}]}});
        assert!(super::link_package_dependencies(&mut t));
        assert_eq!(t["contents"]["dependencies"], serde_json::json!([
            {"guid": "PACKAGE-PRODUCT:grdb_GRDB.GRDB", "name": "GRDB"},
            {"guid": "PACKAGE-PRODUCT:cocoalumberjack_CocoaLumberjack.CocoaLumberjack", "name": "CocoaLumberjack"},
            {"guid": "PACKAGE-PRODUCT:webp_libwebp.libwebp", "name": "libwebp", "platformFilters": [{"platform": "ios"}]}]));
        // complete now: nothing more to add
        assert!(!super::link_package_dependencies(&mut t));
        // objects linking nothing are left as they are
        let mut p = serde_json::json!({"type": "project", "contents": {"targets": []}});
        assert!(!super::link_package_dependencies(&mut p));
        assert!(p["contents"].get("dependencies").is_none());
    }

    #[test]
    fn synchronized_folder_xcframeworks_are_linked() {
        let xcfws: std::collections::HashSet<String> = ["x-ffmpeg".to_string()].into();
        let mut t = serde_json::json!({"type": "target", "contents": {"buildPhases": [
            {"type": "com.apple.buildphase.frameworks", "guid": "fw", "buildFiles": [{"guid": "b0", "fileReference": "other"}]},
            {"type": "com.apple.buildphase.resources", "guid": "rs", "buildFiles": [{"guid": "b1", "fileReference": "x-ffmpeg"}, {"guid": "b2", "fileReference": "png"}]},
            {"type": "com.apple.buildphase.copy-files", "guid": "em", "buildFiles": [{"guid": "b3", "fileReference": "x-ffmpeg", "codeSignOnCopy": "true"}]}]}});
        assert!(super::link_resource_xcframeworks(&mut t, &xcfws));
        let ph = &t["contents"]["buildPhases"];
        assert_eq!(ph[0]["buildFiles"], serde_json::json!([{"guid": "b0", "fileReference": "other"}, {"guid": "b1", "fileReference": "x-ffmpeg"}]));
        assert_eq!(ph[1]["buildFiles"], serde_json::json!([{"guid": "b2", "fileReference": "png"}]));
        // (the embed phase keeps its copy)
        assert_eq!(ph[2]["buildFiles"][0]["fileReference"], "x-ffmpeg");
        assert!(!super::link_resource_xcframeworks(&mut t, &xcfws));
        // a target with no Link Binary phase gets one
        let mut r = serde_json::json!({"type": "target", "contents": {"buildPhases": [
            {"type": "com.apple.buildphase.resources", "guid": "rs", "buildFiles": [{"guid": "b1", "fileReference": "x-ffmpeg"}]}]}});
        assert!(super::link_resource_xcframeworks(&mut r, &xcfws));
        assert_eq!(r["contents"]["buildPhases"][1]["type"], "com.apple.buildphase.frameworks");
        assert_eq!(r["contents"]["buildPhases"][1]["buildFiles"][0]["guid"], "b1");
    }
}

#[cfg(test)]
mod atom_info_tests {
    #[test]
    fn atom_info_load_command_removed() {
        // a thin MH_MAGIC_64 image: LC_UUID (24), LC_ATOM_INFO (16), LC_SOURCE_VERSION (16)
        let mut m = vec![0u8; 32];
        m[0..4].copy_from_slice(&super::MH_MAGIC_64.to_le_bytes());
        let cmds: [(u32, u32); 3] = [(0x1b, 24), (super::LC_ATOM_INFO, 16), (0x2a, 16)];
        m[16..20].copy_from_slice(&3u32.to_le_bytes());
        m[20..24].copy_from_slice(&56u32.to_le_bytes());
        for (c, n) in cmds {
            let mut lc = vec![0xabu8; n as usize];
            lc[0..4].copy_from_slice(&c.to_le_bytes());
            lc[4..8].copy_from_slice(&n.to_le_bytes());
            m.extend(lc);
        }
        m.extend([0u8; 16]);
        let out = super::without_atom_info(&m).unwrap();
        let le = |o: usize| u32::from_le_bytes(out[o..o + 4].try_into().unwrap());
        assert_eq!((le(16), le(20)), (2, 40));
        assert_eq!((le(32), le(56)), (0x1b, 0x2a));
        assert!(out[72..88].iter().all(|&b| b == 0));
        assert_eq!(out.len(), m.len());
        assert!(super::without_atom_info(&out).is_none());
    }
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn icon_composer_icons_typed_for_actool() {
        let d = std::env::temp_dir().join(format!("x86sim-pificon-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let doc = serde_json::json!([
            {"type": "workspace", "signature": "w0", "contents": {"projects": ["p0"]}},
            {"type": "project", "signature": "p0", "contents": {"projectDirectory": d, "targets": [], "groupTree": {"type": "group", "sourceTree": "<group>", "path": "",
                "children": [{"type": "file", "fileType": "wrapper.icon", "sourceTree": "<group>", "path": "AppIcon.icon"}]}}}
        ]);
        let pif = d.join("workspace.pif.json");
        std::fs::write(&pif, doc.to_string()).unwrap();
        super::fix_pif(&pif).unwrap();
        let out: serde_json::Value = serde_json::from_slice(&std::fs::read(&pif).unwrap()).unwrap();
        assert_eq!(out[1]["contents"]["groupTree"]["children"][0]["fileType"], "folder.iconcomposer.icon");
        assert_eq!(out[0]["contents"]["projects"][0], out[1]["signature"]);
        // the same project (signature) with other fixed contents is another object: Swift Build keeps the first one
        let mut other = doc.clone();
        other[1]["contents"]["groupTree"]["children"][0]["path"] = "Other.icon".into();
        std::fs::write(&pif, other.to_string()).unwrap();
        super::fix_pif(&pif).unwrap();
        let out2: serde_json::Value = serde_json::from_slice(&std::fs::read(&pif).unwrap()).unwrap();
        assert_ne!(out2[1]["signature"], out[1]["signature"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod bwrap_note_tests {
    #[test]
    fn apparmor_note_names_sysctl() {
        let a = super::bwrap_unavailable_note(true);
        assert!(a.contains("kernel.apparmor_restrict_unprivileged_userns=1") && a.contains("sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0"), "{a}");
        let g = super::bwrap_unavailable_note(false);
        assert!(g.contains("overlayfs and binfmt_misc"), "{g}");
    }
}
