//! The PATH shims: Mac programs that build scripts run by name, answered on Linux. Each is an `x86sim tool` whose
//! wrapper setup puts in a shim dir (tools.rs):
//!   - shims/cocoapods (CocoaPods runs, xcbuild's script phases, Swift Build's): plutil, ditto, command, codesign
//!     (sweetpad's when Swift Build is installed);
//!   - shims/flutter (after those; also Flutter's builds): strip and install_name_tool (LLVM's, then the __LINKEDIT
//!     string pool padded as dyld wants), clang-darwin.d/clang (the toolchain's clang linking with the SDK's ld64.lld),
//!     dsymutil, ld, lipo, otool, codesign (nothing: xtool signs the finished app), xcodebuild (-version from the
//!     SDK; builds go to xcbuild).
use super::tools;
use crate::macho::{le32, le64, Fat, LoadCommand, LoadCommands, MH_MAGIC_64};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// exec a program (127 when it can't run, as the shell's exec)
fn exec(prog: impl AsRef<std::ffi::OsStr>, args: &[impl AsRef<std::ffi::OsStr>]) -> Result<i32> {
    let e = Command::new(prog.as_ref()).args(args).exec();
    eprintln!("{}: {e}", prog.as_ref().to_string_lossy());
    Ok(127)
}

/// One line to $XCRUN_SHIM_LOG, when set
pub(crate) fn log(line: &str) {
    if let Some(f) = std::env::var_os("XCRUN_SHIM_LOG").filter(|v| !v.is_empty()) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// The shim dirs a CocoaPods run and xcbuild's script phases put first on PATH: CocoaPods', then Flutter's
pub fn path_dirs() -> Vec<PathBuf> {
    ["cocoapods", "flutter"].into_iter().map(|d| shim_dir(d).unwrap_or_else(|_| tools::dirs(tools::Place::Shims(d)).remove(0))).collect()
}

/// A shim dir with its wrappers (and those of the dirs below it) written when missing
pub fn shim_dir(dir: &'static str) -> Result<PathBuf> {
    for t in tools::TOOLS {
        for p in t.places {
            if let tools::Place::Shims(d) = *p {
                if d == dir || d.strip_prefix(dir).is_some_and(|r| r.starts_with('/')) {
                    tools::write_wrapper(&tools::dirs(*p)[0], t.name)?;
                }
            }
        }
    }
    Ok(tools::dirs(tools::Place::Shims(dir)).remove(0))
}

/// The Darwin SDK bundle as the shims find it: $DARWIN_SDK_BUNDLE, else SwiftPM's in $XDG_CONFIG_HOME (~/.config),
/// else ~/.swiftpm
pub fn bundle() -> PathBuf {
    if let Some(b) = std::env::var_os("DARWIN_SDK_BUNDLE").filter(|v| !v.is_empty()) {
        return b.into();
    }
    let b = super::xdg("XDG_CONFIG_HOME", ".config").join("swiftpm/swift-sdks/darwin.artifactbundle");
    if b.is_dir() {
        b
    } else {
        super::home().join(".swiftpm/swift-sdks/darwin.artifactbundle")
    }
}

/// A program on PATH
pub fn on_path(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// The Swift toolchain's bin dir (where `swift` on PATH really is)
pub fn toolchain() -> PathBuf {
    let swift = on_path("swift").unwrap_or_else(|| "/usr/bin/swift".into());
    std::fs::canonicalize(&swift).unwrap_or(swift).parent().map(Path::to_path_buf).unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------ CocoaPods'

/// codesign for CocoaPods' embed scripts (linux.rb makes them call it by name): sweetpad's when Swift Build is
/// installed, else nothing to do (Swift Build signs the app itself)
pub fn codesign(args: Vec<OsString>) -> Result<i32> {
    match super::setup::swiftbuild::sweetpad() {
        Some(sp) => {
            let real = std::fs::canonicalize(&sp).unwrap_or(sp);
            let e = Command::new(&real).arg0("codesign").args(args).exec();
            Err(e).with_context(|| real.display().to_string())
        }
        None => Ok(0),
    }
}

/// macOS has /usr/bin/command (the shell builtin as a program): Ruby's `command -v ccache` (React Native's Podfile
/// helpers) runs it without a shell
pub fn command(args: Vec<OsString>) -> Result<i32> {
    exec("/bin/sh", &[vec![OsString::from("-c"), "command \"$@\"".into(), "command".into()], args].concat())
}

/// ditto SRC... DST (CocoaPods' "Copy generated compatibility header"): a file copied, or a directory's contents merged
/// into DST, DST's parents made; -V and the resource-fork options are ignored
pub fn ditto(args: Vec<OsString>) -> Result<i32> {
    const SKIP: &[&str] = &["-V", "-v", "--rsrc", "--norsrc", "--extattr", "--noextattr", "--qtn", "--noqtn", "--acl", "--noacl", "--keepParent", "-x", "-c", "-k"];
    let mut a: Vec<OsString> = args.into_iter().filter(|a| !a.to_str().is_some_and(|s| SKIP.contains(&s))).collect();
    if a.len() < 2 {
        eprintln!("usage: ditto SRC ... DST");
        return Ok(64);
    }
    let dst = PathBuf::from(a.pop().unwrap());
    let cp = |args: &[&std::ffi::OsStr]| -> Result<i32> { Ok(Command::new("cp").args(args).status()?.code().unwrap_or(1)) };
    for src in a {
        let s = Path::new(&src);
        let rc = if s.is_dir() {
            std::fs::create_dir_all(&dst)?;
            cp(&["-a".as_ref(), s.join(".").as_os_str(), dst.join("").as_os_str()])?
        } else if dst.is_dir() {
            cp(&["-pL".as_ref(), &src, dst.join("").as_os_str()])?
        } else {
            std::fs::create_dir_all(dst.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
            cp(&["-pL".as_ref(), &src, dst.as_os_str()])?
        };
        if rc != 0 {
            return Ok(rc);
        }
    }
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ plutil

const PLUTIL_USAGE: &str = "plutil (x86Sim): -lint, -p, -convert xml1|binary1|json [-o out|-e ext], -extract keypath fmt [-o out] [-raw], \
-replace / -insert keypath -type value (or -bool -integer -float -string -date -data -xml -json), -remove keypath, -create xml1|binary1. \
Key paths use dots; array members are numbers.";

use super::build::xtool::sorted;
use crate::dev::tools::strings;
use plist::Value as P;

/// A plist (XML or binary) or JSON file ("-": stdin)
fn load(path: &str) -> Result<P> {
    let data = if path == "-" {
        let mut v = vec![];
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut v)?;
        v
    } else {
        std::fs::read(path).with_context(|| path.to_string())?
    };
    if data.trim_ascii_start().first().is_some_and(|c| b"{[".contains(c)) {
        // (in the file's order; null has no plist form)
        if let Ok(v) = serde_json::from_slice::<P>(&data) {
            return Ok(v);
        }
    }
    plist::from_bytes(&data).with_context(|| format!("{path}: not a property list"))
}

/// a plist as JSON, dictionaries in their order
struct Json<'a>(&'a P);

impl serde::Serialize for Json<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error, SerializeMap, SerializeSeq};
        match self.0 {
            P::Dictionary(d) => {
                let mut m = s.serialize_map(Some(d.len()))?;
                d.iter().try_for_each(|(k, v)| m.serialize_entry(k, &Json(v)))?;
                m.end()
            }
            P::Array(a) => {
                let mut q = s.serialize_seq(Some(a.len()))?;
                a.iter().try_for_each(|v| q.serialize_element(&Json(v)))?;
                q.end()
            }
            P::Boolean(b) => s.serialize_bool(*b),
            P::Integer(i) => match i.as_signed() {
                Some(i) => s.serialize_i64(i),
                None => s.serialize_u64(i.as_unsigned().unwrap_or(0)),
            },
            P::Real(r) => s.serialize_f64(*r),
            P::String(t) => s.serialize_str(t),
            P::Date(d) => s.serialize_str(&d.to_xml_format()),
            _ => Err(S::Error::custom("invalid object in plist for destination format")),
        }
    }
}

/// str() of a scalar as Python printed it
fn scalar(v: &P) -> String {
    match v {
        P::String(s) => s.clone(),
        P::Boolean(b) => if *b { "True" } else { "False" }.into(),
        P::Integer(i) => i.to_string(),
        P::Real(r) if r.fract() == 0.0 && r.abs() < 1e16 => format!("{r:.1}"),
        P::Real(r) => r.to_string(),
        P::Date(d) => d.to_xml_format().replace('T', " ").trim_end_matches('Z').to_string(),
        // Python's bytes repr
        P::Data(d) => {
            let body: String = d
                .iter()
                .map(|&c| match c {
                    b'\\' => "\\\\".into(),
                    b'\'' => "\\'".into(),
                    b'\t' => "\\t".into(),
                    b'\n' => "\\n".into(),
                    b'\r' => "\\r".into(),
                    0x20..0x7f => (c as char).to_string(),
                    c => format!("\\x{c:02x}"),
                })
                .collect();
            format!("b'{body}'")
        }
        v => format!("{v:?}"),
    }
}

fn dump(v: &P, fmt: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let mut out = vec![];
    match fmt {
        "json" => serde_json::to_writer(&mut out, &Json(v))?,
        // (keys sorted at every level: plistlib writes them so)
        "binary1" => plist::to_writer_binary(&mut out, &sorted(v.clone()))?,
        "xml1" => {
            plist::to_writer_xml(&mut out, &sorted(v.clone()))?;
            out.push(b'\n');
        }
        "raw" => match v {
            P::Boolean(b) => out.extend(if *b { "true" } else { "false" }.bytes()),
            P::Data(d) => out.extend(base64::engine::general_purpose::STANDARD.encode(d).bytes()),
            P::Dictionary(_) | P::Array(_) => bail!(crate::exit::Exit(1, "-raw needs a string, number, boolean, date or data value".into())),
            v => out.extend(scalar(v).bytes()),
        },
        f => bail!(crate::exit::Exit(1, format!("format {f} is not supported here"))),
    }
    Ok(out)
}

fn write(out: &str, data: &[u8]) -> Result<()> {
    if out == "-" {
        let mut o = std::io::stdout().lock();
        o.write_all(data)?;
        if !data.ends_with(b"\n") {
            o.write_all(b"\n")?;
        }
        Ok(())
    } else {
        std::fs::write(out, data).with_context(|| out.to_string())
    }
}

fn pretty(v: &P, ind: usize) -> String {
    let pad = "  ".repeat(ind);
    match v {
        P::Dictionary(d) => {
            let mut keys: Vec<&String> = d.keys().collect();
            keys.sort();
            let items: String = keys.iter().map(|k| format!("{pad}  \"{k}\" => {}\n", pretty(&d[k.as_str()], ind + 1))).collect();
            format!("{{\n{items}{pad}}}")
        }
        P::Array(a) => format!("[\n{}{pad}]", a.iter().enumerate().map(|(i, x)| format!("{pad}  {i} => {}\n", pretty(x, ind + 1))).collect::<String>()),
        P::Boolean(b) => b.to_string(),
        P::String(s) => format!("\"{s}\""),
        v => scalar(v),
    }
}

fn index(s: &str, len: usize) -> Option<usize> {
    let i: i64 = s.trim().parse().ok()?;
    let i = if i < 0 { len as i64 + i } else { i };
    (0..len as i64).contains(&i).then_some(i as usize)
}

/// The value at a dotted key path (array members by number)
fn walk<'a>(mut cur: &'a mut P, parts: &[&str]) -> Option<&'a mut P> {
    for p in parts {
        cur = match cur {
            P::Array(a) => {
                let i = index(p, a.len())?;
                &mut a[i]
            }
            P::Dictionary(d) => d.get_mut(p)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn typed(kind: &str, val: &str) -> Result<P> {
    use base64::Engine;
    Ok(match kind {
        "bool" => P::Boolean(matches!(val.to_lowercase().as_str(), "yes" | "true" | "1")),
        "integer" => P::Integer(val.trim().replace('_', "").parse::<i64>().with_context(|| format!("invalid integer {val:?}"))?.into()),
        "float" => P::Real(val.trim().parse().with_context(|| format!("invalid float {val:?}"))?),
        "string" => P::String(val.into()),
        "date" => P::Date(plist::Date::from_xml_format(val).or_else(|_| plist::Date::from_xml_format(&format!("{val}T00:00:00Z"))).map_err(|_| anyhow::anyhow!("invalid date {val:?}"))?),
        "data" => P::Data(base64::engine::general_purpose::STANDARD.decode(val.trim())?),
        "xml" => plist::from_bytes(val.as_bytes())?,
        "json" => serde_json::from_str(val)?,
        "dictionary" => P::Dictionary(Default::default()),
        "array" => P::Array(vec![]),
        k => bail!(crate::exit::Exit(1, format!("unknown type {k}"))),
    })
}

/// Takes `-o FILE` out of args
fn take_out(rest: &mut Vec<String>) -> Option<String> {
    let i = rest.iter().position(|a| a == "-o")?;
    let o = rest.get(i + 1).cloned();
    rest.drain(i..(i + 2).min(rest.len()));
    o
}

/// plutil, the subset build scripts use (Expo's autolinking, React Native's and CocoaPods' script phases)
pub fn plutil(argv: Vec<OsString>) -> Result<i32> {
    let a = strings(argv);
    let Some((cmd, args)) = a.split_first() else {
        eprintln!("{PLUTIL_USAGE}");
        return Ok(64);
    };
    let fail = |m: String| -> Result<i32> {
        eprintln!("{m}");
        Ok(1)
    };
    match cmd.as_str() {
        "-help" => println!("{PLUTIL_USAGE}"),
        "-lint" => {
            let mut rc = 0;
            for f in args.iter().filter(|x| !x.starts_with('-')) {
                match load(f) {
                    Ok(_) => println!("{f}: OK"),
                    Err(e) => {
                        println!("{f}: {}", e.root_cause());
                        rc = 1;
                    }
                }
            }
            return Ok(rc);
        }
        "-p" => {
            for f in args {
                println!("{}", pretty(&load(f)?, 0));
            }
        }
        "-create" => write(args.get(1).context("-create FORMAT FILE")?, &dump(&P::Dictionary(Default::default()), &args[0])?)?,
        "-convert" => {
            let fmt = args.first().context("-convert FORMAT FILE")?;
            let (mut out, mut ext, mut files) = (None, None, vec![]);
            let mut it = args[1..].iter();
            while let Some(x) = it.next() {
                match x.as_str() {
                    "-o" => out = it.next(),
                    "-e" => ext = it.next(),
                    "-r" | "-s" | "--" => {}
                    _ => files.push(x),
                }
            }
            for f in files {
                let dest = match (out, ext) {
                    (Some(o), _) => o.clone(),
                    (None, Some(e)) => format!("{}.{e}", super::xcbuild::path::splitext(f).0),
                    (None, None) => f.clone(),
                };
                write(&dest, &dump(&load(f)?, fmt)?)?;
            }
        }
        "-extract" => {
            let [kp, fmt, ..] = args else { return fail("plutil: -extract KEYPATH FORMAT FILE".into()) };
            let mut rest: Vec<String> = args[2..].to_vec();
            let raw = rest.iter().any(|x| x == "-raw");
            rest.retain(|x| x != "-raw" && x != "-expect");
            let out = take_out(&mut rest);
            let f = rest.last().context("no file")?;
            let mut root = load(f)?;
            let parts: Vec<&str> = if kp.is_empty() { vec![] } else { kp.split('.').collect() };
            let Some(v) = walk(&mut root, &parts) else {
                return fail(format!("{f}: Could not extract value, error: No value at that key path or invalid key path: {kp}"));
            };
            write(out.as_deref().unwrap_or("-"), &dump(v, if raw { "raw" } else { fmt })?)?;
        }
        "-replace" | "-insert" | "-remove" => {
            let kp = args.first().context("KEYPATH")?;
            let mut rest: Vec<String> = args[1..].to_vec();
            let out = take_out(&mut rest);
            let f = rest.last().context("no file")?.clone();
            let mut root = load(&f)?;
            let head: Vec<u8> = std::fs::read(&f).map(|d| d.into_iter().take(8).collect()).unwrap_or_default();
            let in_fmt = if head.starts_with(b"bplist") {
                "binary1"
            } else if head.trim_ascii_start().first().is_some_and(|c| b"{[".contains(c)) {
                "json"
            } else {
                "xml1"
            };
            let parts: Vec<&str> = if kp.is_empty() { vec![] } else { kp.split('.').collect() };
            let (last, up) = parts.split_last().context("an empty key path")?;
            let parent = walk(&mut root, up).with_context(|| format!("{f}: no value at {kp}"))?;
            if cmd == "-remove" {
                match parent {
                    P::Array(a) => {
                        let i = index(last, a.len()).context("index out of range")?;
                        a.remove(i);
                    }
                    P::Dictionary(d) => {
                        d.remove(last);
                    }
                    _ => bail!("{f}: {kp}: not in a dictionary or array"),
                }
            } else {
                let val = if rest[0] == "-type" {
                    typed(rest.get(1).context("-type TYPE")?, if rest.len() > 3 { &rest[2] } else { "" })?
                } else {
                    typed(rest[0].trim_start_matches('-'), if rest.len() > 2 { &rest[1] } else { "" })?
                };
                match parent {
                    P::Array(a) => match last.trim().parse::<usize>() {
                        _ if last.is_empty() => a.push(val),
                        Ok(i) if i >= a.len() => a.push(val),
                        Ok(i) if cmd == "-insert" => a.insert(i, val),
                        Ok(i) => a[i] = val,
                        Err(e) => bail!("{f}: {last}: {e}"),
                    },
                    P::Dictionary(d) => {
                        if cmd == "-insert" && d.contains_key(last) {
                            return fail(format!("{f}: Could not modify plist, error: Value already exists at key path {kp}"));
                        }
                        d.insert(last.to_string(), val);
                    }
                    _ => bail!("{f}: {kp}: not in a dictionary or array"),
                }
            }
            write(out.as_deref().unwrap_or(&f), &dump(&root, in_fmt)?)?;
        }
        c => {
            eprintln!("plutil: {c} is not supported here");
            return Ok(64);
        }
    }
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ Flutter's / LLVM's

/// Flutter ad hoc signs frameworks mid-build; xtool signs the finished app
pub fn codesign_flutter(args: Vec<OsString>) -> Result<i32> {
    log(&format!("codesign {}", strings(args).join(" ")));
    Ok(0)
}

/// The toolchain's clang, linking with the SDK bundle's ld64.lld (the toolchain's lld refuses iOS; without
/// -mlinker-version clang assumes an old linker and leaves out -platform_version)
pub fn clang(args: Vec<OsString>) -> Result<i32> {
    let ld = format!("-fuse-ld={}", bundle().join("toolset/bin/ld64.lld").display());
    exec(toolchain().join("clang"), &[vec![OsString::from(ld), "-mlinker-version=1200".into()], args].concat())
}

pub fn dsymutil(args: Vec<OsString>) -> Result<i32> {
    exec(bundle().join("toolset/bin/dsymutil"), &args)
}

pub fn ld(args: Vec<OsString>) -> Result<i32> {
    exec(bundle().join("toolset/bin/ld64.lld"), &args)
}

pub fn lipo(args: Vec<OsString>) -> Result<i32> {
    exec("llvm-lipo", &args)
}

pub fn otool(args: Vec<OsString>) -> Result<i32> {
    exec("llvm-otool", &args)
}

fn status(prog: &str, args: &[OsString]) -> Result<i32> {
    Ok(Command::new(prog).args(args).status().with_context(|| prog.to_string())?.code().unwrap_or(1))
}

/// strip via llvm-strip, then the layout dyld insists on (align()); an image that can't be repaired is left
/// unstripped: larger, but loadable
pub fn strip(args: Vec<OsString>) -> Result<i32> {
    strip_with(args, false)
}

/// strip; `objcopy`: without llvm-strip on the host, `llvm-objcopy -x` (the Swift toolchain ships it; the no-Xcode mode's)
pub(crate) fn strip_with(args: Vec<OsString>, objcopy: bool) -> Result<i32> {
    let a = strings(args.clone());
    // the image: the last argument that is no option and not a value-taking option's argument; the output: -o's value, else the image
    let (mut input, mut output, mut prev) = (None, None, "");
    for x in &a {
        if prev == "-o" {
            output = Some(x.as_str());
            prev = "";
            continue;
        } else if matches!(prev, "-arch" | "-s" | "-R" | "-d") {
            prev = "";
            continue;
        }
        if x.starts_with('-') {
            prev = x.as_str();
        } else {
            input = Some(x.as_str());
            prev = "";
        }
    }
    let input = input.context("no file")?;
    let output = output.unwrap_or(input);
    let keep = std::fs::read(input).with_context(|| input.to_string())?;
    let use_objcopy = objcopy && on_path("llvm-strip").is_none();
    let (prog, prog_args): (&str, Vec<OsString>) = if use_objcopy {
        ("llvm-objcopy", vec!["-x".into(), input.into(), output.into()])
    } else {
        // Filter Darwin-only `-no_atom_info` which llvm-strip does not recognize.
        let filtered = args.into_iter().filter(|a| a != "-no_atom_info").collect();
        ("llvm-strip", filtered)
    };
    let out = match Command::new(prog).args(&prog_args).output() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{prog}: {e}");
            return Ok(127);
        }
    };
    let rc = out.status.code().unwrap_or(1);
    if rc != 0 {
        let stderr_str = String::from_utf8_lossy(&out.stderr);
        if stderr_str.contains("unsupported load command") {
            // LLVM llvm-strip lacks support for newer Apple Mach-O load commands (e.g. LC_ATOM_INFO cmd=0x36).
            // Leave the Mach-O binary unstripped (larger, but valid and dyld-loadable).
            std::fs::write(output, &keep)?;
            log(&format!("strip: left {output} unstripped (unsupported Mach-O load command)"));
            return Ok(0);
        }
        let _ = std::io::stdout().write_all(&out.stdout);
        let _ = std::io::stderr().write_all(&out.stderr);
        return Ok(rc);
    }
    let _ = std::io::stdout().write_all(&out.stdout);
    let _ = std::io::stderr().write_all(&out.stderr);
    if !align(Path::new(output)).unwrap_or(false) {
        std::fs::write(output, keep)?;
        log(&format!("strip: left {output} unstripped (layout could not be repaired)"));
    }
    Ok(0)
}

/// install_name_tool via LLVM, then the layout dyld insists on (the image is the last argument, edited in place)
pub fn install_name_tool(args: Vec<OsString>) -> Result<i32> {
    let rc = status("llvm-install-name-tool", &args)?;
    if rc != 0 {
        return Ok(rc);
    }
    let f = PathBuf::from(args.last().context("no file")?);
    if !align(&f)? {
        eprintln!("macho-align: cannot re-align {}", f.display());
        return Ok(1);
    }
    Ok(0)
}

/// xcodebuild for Flutter, CocoaPods and xcbuild's script phases: -version from the SDK xtool built (Flutter and React
/// Native ask it); builds of a workspace, a project or a Swift package go to xcbuild
pub fn xcodebuild_flutter(args: Vec<OsString>) -> Result<i32> {
    if args.iter().all(|a| a.is_empty()) || args.iter().any(|a| a == "-version") {
        xcode_version();
        return Ok(0);
    }
    super::xcbuild::run(args)
}

/// "Xcode V\nBuild version B" from the SDK xtool built (Flutter and React Native ask it)
pub(crate) fn xcode_version() {
    let (x, b) = super::ship::stamp::xcode_version().unwrap_or(("27.0".into(), "27A266a".into()));
    println!("Xcode {x}\nBuild version {b}");
}

// ------------------------------------------------------------------------------------------------ __LINKEDIT alignment

const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;
const LC_CODE_SIGNATURE: u32 = 0x1D;
const PAGE: u64 = 0x4000;

/// llvm-strip and llvm-install-name-tool put the string pool right after the indirect symbol table (4-byte entries):
/// with an odd count it starts on a 4-byte boundary, and dyld refuses images built against a recent SDK ("mis-aligned
/// LINKEDIT string pool"). Apple's tools pad it to 8; this does. Some(None): nothing to do; Some(fixed); None: can't
/// (not a 64-bit image, signed, or the strings not last).
fn align_thin(img: &[u8]) -> Option<Option<Vec<u8>>> {
    if le32(img, 0)? != MH_MAGIC_64 {
        return None;
    }
    let (mut symtab, mut linkedit, mut signed) = (None, None, false);
    let mut cmds = LoadCommands::new(img)?;
    for LoadCommand { off, cmd, .. } in cmds.by_ref() {
        match cmd {
            LC_SYMTAB => symtab = Some(off),
            LC_SEGMENT_64 if img.get(off + 8..off + 24)?.split(|&c| c == 0).next() == Some(b"__LINKEDIT") => linkedit = Some(off),
            LC_CODE_SIGNATURE => signed = true,
            _ => {}
        }
    }
    if cmds.left != 0 {
        return None;
    }
    let (Some(st), Some(le)) = (symtab, linkedit) else { return Some(None) };
    let (stroff, strsize) = (le32(img, st + 16)? as usize, le32(img, st + 20)?);
    let pad = (8 - stroff % 8) % 8;
    if pad == 0 || strsize == 0 {
        return Some(None);
    }
    if signed || stroff + strsize as usize != img.len() {
        return None;
    }
    let mut f = [&img[..stroff], &vec![0; pad], &img[stroff..]].concat();
    f[st + 16..st + 20].copy_from_slice(&((stroff + pad) as u32).to_le_bytes());
    let (vmsize, filesize) = (le64(&f, le + 32)?, le64(&f, le + 48)? + pad as u64);
    f[le + 48..le + 56].copy_from_slice(&filesize.to_le_bytes());
    f[le + 32..le + 40].copy_from_slice(&vmsize.max(filesize.div_ceil(PAGE) * PAGE).to_le_bytes());
    Some(Some(f))
}

/// align_thin over a thin or fat file, in place; false when an image can't be fixed (the file is left alone)
pub fn align(path: &Path) -> Result<bool> {
    let data = std::fs::read(path).with_context(|| path.display().to_string())?;
    let Some(fat) = Fat::parse(&data) else {
        return Ok(match align_thin(&data) {
            None => false,
            Some(None) => true,
            Some(Some(f)) => {
                std::fs::write(path, f)?;
                true
            }
        });
    };
    let (wide, esize) = (fat.wide, fat.entry);
    let mut out = data.get(..8 + fat.count.unwrap_or(0) * esize).context("short fat header")?.to_vec();
    let mut changed = false;
    // the header is all there: every entry reads
    for (i, a) in fat.archs().enumerate() {
        let e = 8 + i * esize;
        let (offset, size, al) = (a.offset as usize, a.size as usize, a.align);
        let img = data.get(offset..offset + size).context("fat slice")?;
        let fixed = match align_thin(img) {
            None => return Ok(false),
            Some(f) => f,
        };
        changed |= fixed.is_some();
        let start = out.len().div_ceil(1 << al) * (1 << al);
        out.resize(start, 0);
        let len = fixed.as_ref().map_or(img.len(), Vec::len);
        out.extend(fixed.as_deref().unwrap_or(img));
        let put = |out: &mut Vec<u8>, o: usize, v: u64| {
            if wide {
                out[o..o + 8].copy_from_slice(&v.to_be_bytes())
            } else {
                out[o..o + 4].copy_from_slice(&(v as u32).to_be_bytes())
            }
        };
        put(&mut out, e + 8, start as u64);
        put(&mut out, e + if wide { 16 } else { 12 }, len as u64);
    }
    if changed {
        std::fs::write(path, out)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a 64-bit image: header, __LINKEDIT, LC_SYMTAB [, LC_CODE_SIGNATURE], symbols, `indirect` 4-byte entries, strings
    fn image(indirect: usize, signed: bool) -> Vec<u8> {
        let strings = b"\0_sym\0\0";
        let header = 32 + 72 + 24 + if signed { 16 } else { 0 };
        let symoff = header + (8 - header % 8) % 8;
        let stroff = symoff + 16 + 4 * indirect;
        let mut b = vec![0u8; stroff + strings.len()];
        let put32 = |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let put64 = |b: &mut Vec<u8>, o: usize, v: u64| b[o..o + 8].copy_from_slice(&v.to_le_bytes());
        put32(&mut b, 0, MH_MAGIC_64);
        put32(&mut b, 16, if signed { 3 } else { 2 });
        put32(&mut b, 32, LC_SEGMENT_64);
        put32(&mut b, 36, 72);
        b[40..50].copy_from_slice(b"__LINKEDIT");
        put64(&mut b, 64, PAGE);
        put64(&mut b, 72, symoff as u64);
        let len = b.len();
        put64(&mut b, 80, (len - symoff) as u64);
        put32(&mut b, 104, LC_SYMTAB);
        put32(&mut b, 108, 24);
        put32(&mut b, 112, symoff as u32);
        put32(&mut b, 116, 1);
        put32(&mut b, 120, stroff as u32);
        put32(&mut b, 124, strings.len() as u32);
        if signed {
            put32(&mut b, 128, LC_CODE_SIGNATURE);
            put32(&mut b, 132, 16);
        }
        b[stroff..].copy_from_slice(strings);
        b
    }

    #[test]
    fn linkedit_padding() {
        let odd = image(1, false);
        assert_eq!(le32(&odd, 120).unwrap() % 8, 4);
        let fixed = align_thin(&odd).unwrap().unwrap();
        let stroff = le32(&fixed, 120).unwrap() as usize;
        assert_eq!((stroff % 8, stroff), (0, le32(&odd, 120).unwrap() as usize + 4));
        assert_eq!(fixed.len(), odd.len() + 4);
        assert_eq!(le64(&fixed, 72).unwrap() + le64(&fixed, 80).unwrap(), fixed.len() as u64);
        assert_eq!((&fixed[stroff..], le64(&fixed, 64).unwrap()), (&b"\0_sym\0\0"[..], PAGE));
        assert!(align_thin(&fixed).unwrap().is_none(), "a second pass changes nothing");
        assert!(align_thin(&image(2, false)).unwrap().is_none());
        assert!(align_thin(&image(1, true)).is_none(), "a signed misaligned image is refused");
        assert!(align_thin(&image(2, true)).unwrap().is_none());

        let dir = std::env::temp_dir().join(format!("x86sim-align-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fat = dir.join("fat");
        let mut blob = vec![0u8; 0x4000];
        blob[..8].copy_from_slice(&[0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 1]);
        let fields = [0x0100000C, 0, 0x4000, odd.len() as u32, 14];
        blob[8..28].copy_from_slice(&fields.map(u32::to_be_bytes).concat());
        blob.extend(&odd);
        std::fs::write(&fat, &blob).unwrap();
        assert!(align(&fat).unwrap());
        let out = std::fs::read(&fat).unwrap();
        let (off, size) = (u32::from_be_bytes(out[16..20].try_into().unwrap()) as usize, u32::from_be_bytes(out[20..24].try_into().unwrap()) as usize);
        assert_eq!((size, off + size), (odd.len() + 4, out.len()));
        assert_eq!(le32(&out[off..], 120).unwrap() % 8, 0);
        let junk = dir.join("junk");
        std::fs::write(&junk, b"not a mach-o image").unwrap();
        assert!(!align(&junk).unwrap());
        assert_eq!(std::fs::read(&junk).unwrap(), b"not a mach-o image");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plutil_values() {
        let v: P = serde_json::from_str(r#"{"b": [1, true, "x"], "a": {"c": 1.5}}"#).unwrap();
        assert_eq!(String::from_utf8(dump(&v, "json").unwrap()).unwrap(), r#"{"b":[1,true,"x"],"a":{"c":1.5}}"#);
        assert_eq!(pretty(&v, 0), "{\n  \"a\" => {\n    \"c\" => 1.5\n  }\n  \"b\" => [\n    0 => 1\n    1 => true\n    2 => \"x\"\n  ]\n}");
        let mut v = v;
        assert_eq!(walk(&mut v, &["b", "2"]).map(|x| scalar(x)), Some("x".into()));
        assert_eq!(walk(&mut v, &["b", "-1"]).map(|x| scalar(x)), Some("x".into()));
        assert!(walk(&mut v, &["b", "3"]).is_none());
        assert_eq!(dump(&P::Real(2.0), "raw").unwrap(), b"2.0");
        assert!(dump(&v, "raw").is_err());
    }
}
