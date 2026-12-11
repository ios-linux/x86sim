#!/bin/bash
# Stage 0 (arm64 plan): build tests/arm64 as plain arm64 iOS-simulator binaries, plus macOS arm64 baselines (run on the
# Mac for comparison). Usage: build/mac-build-arm64-tests.sh <srcdir> <outdir>
set -euo pipefail
# x86Sim: elsewhere (Linux) xcrun is build/linux-bin/xcrun: Linux clang + ld64.lld + sdks/ (build/linux-env.sh)
[ "$(uname)" = Darwin ] || PATH="$(cd "$(dirname "$0")" && pwd)/linux-bin:$PATH"
S=${1:?src}; O=${2:?out}; mkdir -p "$O"
SIM="xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O2"
MAC="xcrun -sdk macosx clang -arch arm64 -O2"
for t in hello bench threads signals fp16 fp16v sharestress icstress fusestress clockprobe timerprobe netprobe stackovf aioprobe codefill suspstress; do $SIM -o "$O/$t.sim" "$S/$t.c"; done
# Platforms 1: x86sim aot's builder process (icstress) for tvOS and watchOS runtimes: dyld_sim runs only a main
# executable of its own platform
xcrun -sdk appletvsimulator clang -arch arm64 -mtvos-simulator-version-min=17.0 -O2 -o "$O/icstress-tvos.sim" "$S/icstress.c"
xcrun -sdk watchsimulator clang -arch arm64 -mwatchos-simulator-version-min=10.0 -O2 -o "$O/icstress-watchos.sim" "$S/icstress.c"
xcrun -sdk xrsimulator clang -target arm64-apple-xros1.0-simulator -O2 -o "$O/icstress-xros.sim" "$S/icstress.c"
$MAC -o "$O/bench.mac" "$S/bench.c"
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O1 -fobjc-arc -framework Foundation -o "$O/cfprobe.sim" "$S/cfprobe.m"
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O1 -fobjc-arc -framework Foundation -o "$O/threxit.sim" "$S/threxit.m"
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O1 -fobjc-arc -framework Foundation -o "$O/plist.sim" "$S/plist.m"
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O1 -fobjc-arc -framework Foundation -o "$O/crashsig.sim" "$S/crashsig.m"
# GitHub issue #264: open_dprotected_np & co. with a bad path (EFAULT, not a fault in the thunk), openat_dprotected_np
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -O1 -fobjc-arc -framework Foundation -o "$O/dprotfault.sim" "$S/dprotfault.m"
# probes that had no line here (built by hand from their headers' commands)
for t in threadstack deadname forkstress sigmaskprobe fcntlprobe setattrprobe gheapzero dualbind; do $SIM -O1 -o "$O/$t.sim" "$S/$t.c"; done
# GitHub issue #231: a stop-the-world GC over many threads, and the library its dyld workers dlopen / dlclose
$SIM -o "$O/gcsuspend.sim" "$S/gcsuspend.c"
$SIM -dynamiclib -install_name @rpath/gcsuspend-lib.dylib -o "$O/gcsuspend-lib.dylib" "$S/gcsuspend-lib.c"
# and the incremental GC's reads: thread_get_state of threads that are not suspended
$SIM -o "$O/getstaterun.sim" "$S/getstaterun.c"
# and its native fault in dyld_sim's loader scan: images whose mach header is not a valid one (gcsuspend-lib.dylib too)
$SIM -Wall -o "$O/dyldscan.sim" "$S/dyldscan.c"
# and its install race: a memory entry of a 16K unit holding 4K pages of other mappings leaves those alone
$SIM -Wall -o "$O/memshare.sim" "$S/memshare.c"
# and a null-dereference handler that edits the context while a GC suspends and reads the faulting threads
$SIM -Wall -o "$O/sigctxgc.sim" "$S/sigctxgc.c"
xcrun -sdk iphonesimulator clang -arch arm64 -mios-simulator-version-min=17.0 -mcpu=apple-m1 -O1 -o "$O/fp16x.sim" "$S/fp16x.c"
for k in sim mac; do
  if [ $k = sim ]; then sdk=iphonesimulator; tgt=arm64-apple-ios17.0-simulator; else sdk=macosx; tgt=arm64-apple-macos14.0; fi
  xcrun -sdk $sdk clang -target $tgt -O2 -fno-objc-arc -c "$S/objcpart.m" -o "$O/objcpart.$k.o"
  xcrun -sdk $sdk swiftc -target $tgt -O "$S/objcswift.swift" "$O/objcpart.$k.o" -lobjc -o "$O/objcswift.$k"
done
xcrun -sdk iphonesimulator swiftc -target arm64-apple-ios17.0-simulator -O -o "$O/sleepprobe.sim" "$S/sleepprobe.swift"
rm -f "$O"/*.o
ls -l "$O"
