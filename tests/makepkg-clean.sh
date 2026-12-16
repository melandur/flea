#!/usr/bin/env bash
# makepkg -c and -C delete $srcdir, and the PKGBUILD has no source array, so in a checkout $srcdir
# is the tree's own src/. The PKGBUILD refuses the two flags there. This drives the real makepkg
# against the shipped PKGBUILD, and never in the checkout: every run is made from inside a fixture
# holding the PKGBUILD beside a src/ of one stand-in file, which is the most a run here can delete.
# -o stops makepkg once its sources are ready, so nothing is built and the suite takes seconds.
set -u
. "$(dirname "$0")/../tools/flea-sandbox-guard"
cd "$(dirname "$0")/.." || exit 1
command -v makepkg > /dev/null || { echo "makepkg-clean.sh: makepkg is not installed" >&2; exit 1; }

D="$FIXTURE_ROOT/flea-makepkg-clean-$$"
cleanup() { sandbox_remove "$D"; }
trap cleanup EXIT HUP INT TERM
sandbox_make "$D"

pass=0
fail=0
check() {
    if [ "$2" = "$3" ]; then pass=$((pass + 1)); echo "ok   $1"
    else fail=$((fail + 1)); echo "FAIL $1: expected [$2] got [$3]"; fi
}

# A checkout in miniature: a PKGBUILD beside a src/ with something in it to lose.
tree() {
    sandbox_scratch "$D/$1"
    mkdir -p "$D/$1/src"
    echo 'fn main() {}' > "$D/$1/src/main.rs"
    cp "$2" "$D/$1/PKGBUILD"
}
# makepkg from inside the fixture, or not at all. Every directory makepkg can be configured with is
# named here, because a makepkg.conf that sets BUILDDIR would otherwise decide which case this is.
# Sample: run "$D/tree" "$D/tree" -C  answers makepkg's exit status, its output left in $D/out.log.
run() {
    local dir=$1 builddir=$2
    shift 2
    (
        cd "$dir" || exit 99
        case "$(pwd -P)" in "$SANDBOX_ROOT"/*) ;; *) exit 99 ;; esac
        env -u SOURCE_DATE_EPOCH BUILDDIR="$builddir" PKGDEST="$dir" SRCDEST="$dir" SRCPKGDEST="$dir" LOGDEST="$dir" \
            makepkg -o -d -m "$@" > "$D/out.log" 2>&1
    )
    echo $?
}
kept() { [ -f "$1/src/main.rs" ] && echo kept || echo GONE; }
refusals() { grep -c "which is this checkout's source tree" "$D/out.log"; }

# The controls come first: with the guard cut out the trap has to be real on this makepkg, or every
# refusal below guards nothing. -c has no control of its own, because makepkg cleans up only after
# a finished build and this suite builds nothing; the PKGBUILD's comment carries that measurement.
guard='^if (( \${CLEANUP:-0}'
sed "/$guard/,/^fi\$/d" PKGBUILD > "$D/PKGBUILD.unguarded"
check "the PKGBUILD carries the guard these controls cut out" "1 0" "$(grep -c "$guard" PKGBUILD) $(grep -c "$guard" "$D/PKGBUILD.unguarded")"
tree bare "$D/PKGBUILD.unguarded"
check "unguarded, makepkg -C is taken" 0 "$(run "$D/bare" "$D/bare" -C)"
check "and src/ is emptied before anything is built" GONE "$(kept "$D/bare")"
# makepkg works in BUILDDIR/<pkgname>/src, so a BUILDDIR that is the parent of a checkout named
# for the package lands on the same src/ by another road.
tree flea "$D/PKGBUILD.unguarded"
check "unguarded, a BUILDDIR that is the checkout's parent empties src/ too" "0 GONE" "$(run "$D/flea" "$D" -C) $(kept "$D/flea")"

tree tree PKGBUILD
check "makepkg -C in the checkout is refused" 1 "$(run "$D/tree" "$D/tree" -C)"
check "with the sentence that says why, and src/ whole" "1 kept" "$(refusals) $(kept "$D/tree")"
check "the sentence names the directory it kept" 1 "$(grep -cF "would delete $(cd "$D/tree" && pwd -P)/src," "$D/out.log")"
check "makepkg -c in the checkout is refused" 1 "$(run "$D/tree" "$D/tree" -c)"
check "the same way" "1 kept" "$(refusals) $(kept "$D/tree")"
check "the long spellings are the same two flags" "1 1" "$(run "$D/tree" "$D/tree" --cleanbuild) $(run "$D/tree" "$D/tree" --clean)"
tree flea PKGBUILD
check "-C with the checkout's parent as BUILDDIR is refused" "1 1 kept" "$(run "$D/flea" "$D" -C) $(refusals) $(kept "$D/flea")"

# What the guard must not cost: a plain run, the flags where they are harmless, and any other reader.
check "a plain run goes through" "0 0 kept" "$(run "$D/tree" "$D/tree") $(refusals) $(kept "$D/tree")"
check "-C with BUILDDIR elsewhere goes through and cleans that" "0 0 kept" "$(run "$D/tree" "$D/elsewhere" -C) $(refusals) $(kept "$D/tree")"
check "and that is where makepkg worked" yes "$([ -d "$D/elsewhere/flea/src" ] && echo yes || echo no)"
# tests/package.sh reads the PKGBUILD this way, under set -u and with none of makepkg's variables.
check "a shell that only reads the file is not stopped" "read flea" "$(bash -c 'set -u; . ./PKGBUILD && echo "read $pkgname"' 2>&1)"

echo "makepkg-clean: $pass passed, $fail failed"
exit "$fail"
