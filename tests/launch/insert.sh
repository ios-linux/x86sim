#!/bin/bash
# An app's own DYLD_INSERT_LIBRARIES loads, alongside the device's (libsimshim, ...), as on Apple's simulator: launchd_sim
# forced the device's list on every job, so a user's library never loaded (#231). Builds tests/launch/insmark.c (its
# constructor writes a line with the DYLD_INSERT_LIBRARIES it sees), launches an installed app with it through
# `x86sim launch --env` and simctl's SIMCTL_CHILD_*, and checks the line: the device's list first, then the user's.
# Usage: tests/launch/insert.sh PHONE [BUNDLE_ID]   (a running device; default app: its first user app)
# X86SIM_ROOT / X86SIM_BIN: the checkout and x86sim to use. Needs tools/launcher built (cargo build --release) and the SDKs (build/linux-env.sh).
set -u
T=$(cd "$(dirname "$0")" && pwd)
X86SIM_ROOT=${X86SIM_ROOT:-$(cd "$T/../.." && pwd)}; export X86SIM_ROOT
A=${X86SIM_BIN:-$X86SIM_ROOT/tools/launcher/target/release/x86sim}
[ -x "$A" ] || { echo "SKIP: $A not built"; exit 0; }
phone=${1:?usage: insert.sh PHONE [BUNDLE_ID]}
bid=${2:-$("$A" --phone "$phone" listapps | awk '$2 == "User" { print $1; exit }')}
[ -n "$bid" ] || { echo "SKIP: no user app on $phone"; exit 0; }
. "$X86SIM_ROOT/build/linux-env.sh" || exit 1
W=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/x86sim-test.XXXXXX"); trap 'rm -rf "$W"' EXIT
$SIMCC_ARM64 -dynamiclib -o "$W/libinsmark.dylib" "$T/insmark.c" || { echo "FAIL: build insmark"; exit 1; }
# the device's own list (its sim.env, what launchd_sim gives every job)
dir=$("$A" device list --json | python3 -c 'import json, sys; p = sys.argv[1]; print(next((d["path"] for d in json.load(sys.stdin)["phones"] if p in (d["name"], d["id"])), ""))' "$phone")
dev=$(sed -n 's/^DYLD_INSERT_LIBRARIES=//p' "$dir/sim.env" 2>/dev/null)
[ -n "$dev" ] || { echo "FAIL: no DYLD_INSERT_LIBRARIES in $dir/sim.env"; exit 1; }
lib=/Volumes/SystemRoot$W/libinsmark.dylib
fail=0
# check HOW LAUNCH...: the marker's line after the launch
check() {
	local how=$1; shift
	rm -f "$W/mark"
	"$A" --phone "$phone" terminate "$bid" > /dev/null 2>&1
	"$@" > "$W/launch.log" 2>&1 || { echo "FAIL $how: launch: $(cat "$W/launch.log")"; fail=1; return; }
	for _ in $(seq 20); do [ -s "$W/mark" ] && break; sleep 0.5; done
	local line; line=$(head -1 "$W/mark" 2>/dev/null)
	case $line in
	"insmark loaded pid "*" insert ${dev:+$dev:}$lib") echo "ok $how: $line" ;;
	"") echo "FAIL $how: $lib never loaded"; fail=1 ;;
	*) echo "FAIL $how: $line (expected the list ${dev:+$dev:}$lib)"; fail=1 ;;
	esac
}
check "launch --env" "$A" --phone "$phone" launch --env "DYLD_INSERT_LIBRARIES=$lib" --env "INSMARK_OUT=/Volumes/SystemRoot$W/mark" "$bid"
check "SIMCTL_CHILD_" env "SIMCTL_CHILD_DYLD_INSERT_LIBRARIES=$lib" "SIMCTL_CHILD_INSMARK_OUT=/Volumes/SystemRoot$W/mark" "$A" --phone "$phone" launch "$bid"
"$A" --phone "$phone" terminate "$bid" > /dev/null 2>&1
exit $fail
