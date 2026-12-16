#!/bin/sh
# Build LCD Studio (Rust, GNU toolchain): ./build.sh build --release | ./build.sh test
# Needs: rustup toolchain stable-x86_64-pc-windows-gnu, target x86_64-pc-windows-gnullvm, and its rust-mingw component.
# The toolchain's own linker tools live in its rustlib folder; put them on PATH.
export PATH="$HOME/.cargo/bin:$PATH"
SYSROOT="$(rustc --print sysroot 2>/dev/null)"
[ -n "$SYSROOT" ] || SYSROOT="$HOME/.rustup/toolchains/stable-x86_64-pc-windows-gnu"
command -v cygpath >/dev/null 2>&1 && SYSROOT="$(cygpath -u "$SYSROOT")"
BIN="$SYSROOT/lib/rustlib/x86_64-pc-windows-gnu/bin"
export PATH="$BIN:$BIN/self-contained:$PATH"
exec cargo "$@"
