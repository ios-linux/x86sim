<div align="center">

# x86Sim

### Apple's iOS Simulator on Linux. No Mac required.

Run the real iPhone, iPad, Apple TV, Apple Watch and Apple Vision Pro simulators on an ordinary x86-64 Linux PC.
Build your app, run it, test it, debug it and ship it, without leaving Linux.

[![Latest release](https://img.shields.io/github/v/release/x86sim/x86sim?label=download&color=f59e0b)](https://github.com/x86sim/x86sim/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
[![Platform: Linux x86-64](https://img.shields.io/badge/platform-Linux%20x86--64-informational)](#requirements)

[**Download**](https://github.com/x86sim/x86sim/releases/latest) · [Quick start](#quick-start) · [What you can do](#what-you-can-do) · [For AI agents](#for-ai-agents) · [Documentation](#documentation) · [vs Apple's Simulator](docs/PARITY.md)

<img src="docs/screens/hero.webp" alt="x86Sim on Linux: an iPhone 17 Pro running iOS 27.2 at its home screen, with its controls, memory, CPU and tools beside it" width="100%">

</div>

## What is x86Sim?

Apple ships its device simulators for Macs only. **x86Sim runs those same simulators, unmodified, on Linux.**

One download gives you x86Sim's hub, in a window of its own or any browser tab. It fetches iOS straight from Apple,
sets itself up, and boots a real simulated iPhone: the same home screen, the same Settings, Safari, Photos, Maps and
Files, the same system frameworks your app links against. Then add an iPad, an Apple TV, an Apple Watch or an Apple
Vision Pro, and run them all at once.

- **No Mac.** Everything runs on your Linux PC, including building apps.
- **No Apple ID to get started.** The simulators download from Apple's public catalogue, the one Xcode reads.
- **Not a lookalike.** These are Apple's own simulator runtimes. In our coverage suite, which checks the public
  frameworks of the SDK one by one, x86Sim gave the same results as Apple's Simulator on a Mac on all four
  platforms ([how it compares](docs/PARITY.md)).
- **Free and open source**, GPL-3.0-or-later.

**Built on the work of others.** x86Sim stands on [Darling](https://github.com/darlinghq/darling), which runs macOS's
own userland (XNU, launchd, the Mach server) on Linux; [dynarmic](https://github.com/azahar-emu/dynarmic), the ARM64
recompiler behind its translation of Apple's arm64 code to x86-64; and
[metal2vulkan](https://github.com/steelbrain/metal2vulkan), which draws Metal through Vulkan. Without them there would be
no x86Sim. The rest are in [credits](#license-and-credits).

<div align="center">
<a href="docs/screens/demo.mp4"><picture>
<source srcset="docs/screens/demo.avif" type="image/avif">
<img src="docs/screens/demo.webp" alt="x86Sim in use: opening an iPhone and using Maps and Settings, unfolding the iPhone Duo in 3D, and moving through an Apple TV with its Siri Remote" width="100%">
</picture></a>
</div>

## Quick start

1. Download `x86sim-*-x86_64.AppImage` from the [latest release](https://github.com/x86sim/x86sim/releases/latest).
2. Make it executable and run it:
   ```sh
   chmod +x x86sim-*-x86_64.AppImage
   ./x86sim-*-x86_64.AppImage
   ```
3. Follow the **Setup** page. It checks your computer, downloads iOS 27.2 from Apple (about 8 GB), gets it ready
   and creates your first iPhone.

That's it. On most distributions nothing is installed outside your home directory and no root is needed. Where
unprivileged user namespaces are blocked (Ubuntu's default, for example), Setup asks for your password once.

For an Apple TV, an Apple Watch or an Apple Vision Pro, download tvOS, watchOS or visionOS on the **Versions** page,
then choose **Add device**.

## What you can do

<table>
<tr>
<td width="50%"><img src="docs/screens/iphone.webp" alt="An iPhone running Apple Maps in x86Sim, with its live memory and CPU use per process"></td>
<td width="50%"><img src="docs/screens/ipad.webp" alt="An iPad Pro in landscape running Apple Maps over Manhattan in x86Sim"></td>
</tr>
<tr>
<td valign="top"><b>Run real iOS.</b> Every device boots to its home screen with Apple's stock apps. Click to tap, drag to swipe, type on your keyboard, paste from your Linux clipboard.</td>
<td valign="top"><b>85 device models.</b> iPhone 11 to iPhone 18 Pro Max, every current iPad, Apple TV 4K, Apple Watch and Apple Vision Pro. Run several at once; each has its own apps and data.</td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/duo.webp" alt="The dual-screen iPhone Duo in 3D, half open, its inner screen live, with the hinge controls beside it"></td>
<td width="50%"><img src="docs/screens/vision-pro.webp" alt="An Apple Vision Pro running in x86Sim, showing its Home View in a room"></td>
</tr>
<tr>
<td valign="top"><b>Fold the iPhone Duo.</b> The dual-screen iPhone opens and closes on a hinge slider, in 3D, with both screens live. Check your layouts in every pose.</td>
<td valign="top"><b>Apple Vision Pro on your desktop.</b> Look and pinch with the mouse, open the Home View with the Digital Crown, and run visionOS apps in a rendered room.</td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/apple-tv.webp" alt="An Apple TV running tvOS Settings in x86Sim, with its Siri Remote beside it"></td>
<td width="50%"><img src="docs/screens/apple-watch.webp" alt="An Apple Watch Ultra showing its app grid in x86Sim"></td>
</tr>
<tr>
<td valign="top"><b>Apple TV</b>, with a Siri Remote on screen and your arrow keys.</td>
<td valign="top"><b>Apple Watch</b>, with a Digital Crown and side button.</td>
</tr>
</table>

### Build, run and ship apps from Linux

x86Sim includes a complete app toolchain, so the whole loop happens on one machine:

```sh
x86sim dev setup                      # install the toolchain into your home directory (no root)
x86sim dev new HelloApp               # a new SwiftUI app
x86sim dev run HelloApp               # build it, install it on a device and launch it
```

- **Your stack works.** Swift and SwiftUI, Objective-C, React Native and Expo, Flutter, Kotlin Multiplatform,
  .NET for iOS, Rust (Tauri, Dioxus, Bevy), Capacitor, Cordova, NativeScript, Godot and Unity projects, and
  existing Xcode projects.
- **Install what you already have.** Drop a simulator build, an `.ipa` or an `.xcarchive` on a device.
- **Go to a real iPhone and the App Store.** Pair an iPhone, install and debug on it, then sign and upload to
  TestFlight and App Store Connect, all from Linux.

See [Building and shipping apps](docs/BUILDING-APPS.md).

### Test and debug like you would in Xcode

- **XCTest and XCUITest** runs with per-test results and JUnit XML for CI.
- **LLDB** with breakpoints, stepping and Swift values. **A CPU profiler** in the style of Instruments' Time
  Profiler.
- **Web Inspector** for Safari and your app's web views. **A network inspector** that can mock responses.
- **Accessibility Inspector**: click any element to see what VoiceOver sees, and run an audit that finds missing
  labels, small touch targets and low contrast, with a fix for each.
- **Everything `simctl` does**: push notifications, location and routes, dark mode, Dynamic Type, status bar
  overrides for clean screenshots, Face ID, screen recording, and more.

- **In CI**: a GitHub Action boots devices on Linux runners ([CI](docs/CI.md)), with the same steps for GitLab CI and self-hosted
  machines. Set a device's environment in one command, compare screens with baselines, and start from saved devices.

See [Testing](docs/TESTING.md) and [Debugging, profiling and Web Inspector](docs/DEBUGGING.md).

### Share any device by link

<img src="docs/screens/browser.webp" alt="An x86Sim iPhone shared by link and opened watch-only in another browser, showing Safari with live CPU and memory figures" width="100%">

The hub runs in your browser, so every device is a tab with live video, sound, touch and keyboard. Send a link to a
teammate, a designer or a client over Tailscale or a Cloudflare tunnel: watch-only, or with full control. It works
from a phone's browser too, with real multi-touch.

## For AI agents

x86Sim was built so a coding agent can do what a human tester does: run the app, look at the screen, tap through
it and check the result.

<img src="docs/screens/agent.webp" alt="An AI agent reading an iPhone's screen as text and tapping an element by its reference" width="100%">

- **The screen as text.** One call returns every element on screen with a stable reference. The agent taps, types
  and scrolls by reference and gets the next screen back, so it doesn't need a screenshot for every step. Text
  drawn as pixels, in games for example, is read by OCR.
- **More than 120 tools over MCP.** Build, install, launch, read logs and crashes, run tests, debug, profile,
  inspect the network and the web view, audit accessibility, set location, send a push.
- **Devices on demand.** A pool keeps devices booted. An agent takes one, uses it and hands it back clean, so
  several agents and CI jobs can work in parallel.
- **A human in the loop.** Open the agent's device in your browser and watch, or take over.

```sh
claude mcp add x86sim -- /path/to/x86sim-*.AppImage mcp
```

An agent on another machine reaches the same tools over HTTP through `x86sim serve` (Tailscale, cloudflared), with an
agent link or by signing in with OAuth (claude.ai, ChatGPT): [MCP over HTTP](docs/AGENT-TOOLS.md#from-another-machine-mcp-over-http).

Agents that work from a shell can use the skill file in [skills/x86sim/SKILL.md](skills/x86sim/SKILL.md). See
[x86Sim for AI agents](docs/AGENT-TOOLS.md).

## Requirements

| | |
|---|---|
| **OS** | x86-64 Linux with glibc 2.39 or newer: Ubuntu 24.04+, Debian 13, Fedora 40+, Arch and derivatives, NixOS (with `appimage-run`, see [NixOS and containers](docs/USAGE.md#nixos-and-containers)); also in podman / docker containers |
| **Windows** | Through WSL 2: devices render on the CPU, and the hub opens in a Windows browser (see [Windows](docs/USAGE.md#windows-wsl-2)) |
| **Kernel** | Linux 6.11 or newer recommended (older kernels run, slower; Ubuntu 24.04: `linux-generic-hwe-24.04`) |
| **CPU** | x86-64 with SSE4.1, POPCNT and CX16 (any PC from the last decade) |
| **GPU** | A Vulkan GPU and driver: NVIDIA (proprietary driver), AMD or Intel (Mesa). Optional: without one, or if you prefer, devices draw on the CPU |
| **Memory** | 8 GB minimum, 16 GB recommended |
| **Disk** | 45 GB free while iOS downloads and unpacks |

Everything else is inside the AppImage. It updates itself, on a stable or a pre-release channel.

Apple's license allows its simulators only on Apple-branded computers. Read
[Apple's software and terms](#apples-software-and-terms) before you use x86Sim.

## Supported devices

| Device | System | Models | Input |
|---|---|---|---|
| **iPhone** | iOS 27 | iPhone 11 to iPhone 18 Pro Max, and the dual-screen iPhone Duo | Touch and gestures, keyboard, Home, lock and volume |
| **iPad** | iPadOS 27 | iPad, iPad mini, iPad Air, iPad Pro | Touch and gestures, keyboard, pointer |
| **Apple TV** | tvOS 27 | Apple TV 4K | Siri Remote on screen; arrow keys, Return and Escape |
| **Apple Watch** | watchOS 27 | Series 9 to 12, SE 3, Ultra 2 to 4 | Touch, Digital Crown, side button |
| **Apple Vision Pro** | visionOS 27 | At 4K or at 1080p | Look and pinch with the mouse, Digital Crown |

<img src="docs/screens/versions.webp" alt="The Versions page in x86Sim: simulators installed on this computer and those available from Apple" width="100%">

Simulators come straight from Apple's own catalogue. Each copy is downloaded on your machine and is never
redistributed. iOS 27.2 is the default; the Versions page lists the other releases Apple offers.

## How it works

x86Sim downloads a simulator from Apple and runs it as it is. Three things make that possible on a Linux PC:

- **A macOS-compatible system layer** ([Darling](https://github.com/darlinghq/darling)) loads Apple's programs and
  answers their system calls. Each device runs in its own container.
- **A translator** ([dynarmic](https://github.com/azahar-emu/dynarmic)) turns the simulator's arm64 code into
  x86-64 code. Most of it is translated ahead of time, once, so devices boot and apps launch quickly.
- **Metal on Vulkan** ([metal2vulkan](https://github.com/steelbrain/metal2vulkan)) draws Apple's graphics on your
  GPU.

Small stand-ins replace what a Mac would provide around the simulator: the display, input, audio, networking and
file services. [ARCHITECTURE.md](docs/ARCHITECTURE.md) has the full picture.

x86Sim cannot run encrypted App Store apps. App Store downloads are encrypted with FairPlay for the device they were
bought on; x86Sim does not remove that encryption and refuses to install them. Use a development, ad-hoc or enterprise
build, or build from source.

## What doesn't work yet

x86Sim is young. The simulators boot, stock and third-party apps run, and the tools above work. Known gaps:

- **Some of Instruments is missing**: there is a CPU profiler, but no Allocations or Leaks, no memory graph and
  no view debugger.
- **Hardware the simulator doesn't have**: no camera, accelerometer, Apple Pencil, external displays or CarPlay.
- **Pairing an Apple Watch** with an iPhone (`x86sim pair`) applies when both devices restart, not at once.
- **Sound** plays in the hub, in its app window or a browser tab, once you turn it on. Playing it through PipeWire on
  Linux as well is opt-in (`X86SIM_AUDIO=1`).
- **Apple Intelligence** (FoundationModels) needs a Mac to answer, as it does in Apple's own simulator.

[PARITY.md](docs/PARITY.md) compares every area with Apple's Simulator, gaps included, and says how each was
checked.

## Documentation

| | |
|---|---|
| [Using x86Sim](docs/USAGE.md) | The hub (x86Sim's window, also in any browser), the `x86sim` command line, device builds, the device pool, sharing |
| [Building and shipping apps](docs/BUILDING-APPS.md) | The app toolchain: every supported framework, real devices, TestFlight and the App Store |
| [Testing](docs/TESTING.md) | XCTest, XCUITest and the Accessibility Inspector |
| [Debugging, profiling and Web Inspector](docs/DEBUGGING.md) | LLDB, the CPU profiler, Web Inspector |
| [x86Sim for AI agents](docs/AGENT-TOOLS.md) | The screen as text, actions, and every MCP tool |
| [x86Sim and Apple's Simulator](docs/PARITY.md) | A feature-by-feature comparison, and how it was verified |
| [Architecture](docs/ARCHITECTURE.md) | How it works, part by part; [Metal](docs/METAL.md); [wire formats](docs/protocols) |
| [Developing x86Sim](docs/DEVELOPMENT.md) | Building from source, the repository layout, [releases](docs/RELEASE.md) |

## Building from source

```sh
git lfs install                                  # Darling's ICU keeps its data in Git LFS
git config --global url.https://github.com/.insteadOf git@github.com:   # only without an SSH key on GitHub
git clone --recursive https://github.com/x86sim/x86sim.git
cd x86sim
cp x86sim.env.example x86sim.env

make darling-install                             # the system layer; asks for sudo
make mtlvk                                       # Metal on Vulkan
linux/arm64jit/install.sh                        # the arm64 translator
(cd tools/launcher && cargo build --release)     # x86sim (cli/x86sim links to it): the commands and the hub
cli/x86sim open                                  # the hub in an app window
```

Everything builds on Linux. [DEVELOPMENT.md](docs/DEVELOPMENT.md) covers the dependencies and day-to-day use.

## Apple's software and terms

x86Sim contains no Apple software, and Apple's simulator runtimes, SDKs and Xcode are never redistributed. Simulator
runtimes download on your own machine from Apple's public catalogue, and SDK pieces come from your own copy of Xcode.
Apple's Xcode and Apple SDKs Agreement allows its SDKs and simulators only on Apple-branded computers, so running them
on any other PC is outside Apple's terms. If you publish to the App Store or run a commercial service with x86Sim,
read the Apple Developer Program License Agreement too.

*This is not legal advice.*

## License and credits

x86Sim is free software, licensed under the [GNU General Public License v3.0 or later](LICENSE). Bundled components
keep their own licenses; see [NOTICE](NOTICE). Using the x86Sim name, wrapping it, and crediting it in your own
project: [TRADEMARKS.md](TRADEMARKS.md).

x86Sim builds on these projects, and thanks their authors:

- [Darling](https://github.com/darlinghq/darling): macOS's userland on Linux (XNU, launchd, darlingserver), what every
  device runs in; used through the [x86sim fork](https://github.com/x86sim/darling)
- [dynarmic](https://github.com/azahar-emu/dynarmic): the ARM64 recompiler behind x86Sim's translator; used through the
  [x86sim fork](https://github.com/x86sim/dynarmic)
- [metal2vulkan](https://github.com/steelbrain/metal2vulkan): Metal on Vulkan, every device's graphics; used through
  the [x86sim fork](https://github.com/x86sim/metal2vulkan)
- [omarchy-apple-dev](https://github.com/joshuaswarren/omarchy-apple-dev): the app toolchain `x86sim dev` derives from
- [AssetKit](https://github.com/joshuaswarren/AssetKit): the asset catalog compiler behind `x86sim dev`'s actool; used
  through the [x86sim fork](https://github.com/x86sim/AssetKit)
- [Mesa](https://mesa3d.org)'s lavapipe: Vulkan on the CPU, for machines without a usable GPU
- [WebKit](https://webkit.org)'s Web Inspector: the inspector for Safari and web views on a device
- [rcodesign](https://github.com/indygreg/apple-platform-rs): signing apps without a Mac
- [ipsw](https://github.com/blacktop/ipsw) and [7-Zip](https://www.7-zip.org): taking apart Apple's downloads (runtimes,
  dyld caches, Xcode)
- [astcenc](https://github.com/ARM-software/astc-encoder) and [lzfse](https://github.com/lzfse/lzfse): texture and
  compression formats Apple's code uses

Each fork carries its changes on a branch named `x86sim`. The work goes both ways: Darling has taken x86Sim's fixes
(darlingserver, its XNU, Foundation, Swift and more) and builds on two of x86Sim's forks, dynarmic (its
[dynarmic](https://github.com/darlinghq/dynarmic), for ARM64 programs) and AssetKit (in darling-swift); metal2vulkan
has taken x86Sim's fixes too.

Apple, iPhone, iPad, Apple TV, Apple Watch, Apple Vision Pro, iOS, Xcode and Metal are trademarks of Apple Inc.
x86Sim is not affiliated with or endorsed by Apple.
