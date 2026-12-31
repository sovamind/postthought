#!/bin/sh
# Cross-builds the Windows program on Linux. Needs mingw-w64 and
# `rustup target add x86_64-pc-windows-gnu`.
#
# The link step uses the lld that comes with Rust. GNU ld older than 2.39 or so
# can produce a program that crashes on start, because Windows "relocates" its
# thread-local offsets. GCC ignores -fuse-ld on some systems, hence the wrapper.
set -eu
cd "$(dirname "$0")"
LLD="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/gcc-ld/ld.lld"
wrapper="$PWD/target/link-with-lld.sh"
mkdir -p target
cat > "$wrapper" <<EOF
#!/bin/sh
case "\$1" in
  */collect2 | */ld) shift; exec "$LLD" "\$@" ;;
  *) exec "\$@" ;;
esac
EOF
chmod +x "$wrapper"
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-wrapper -C link-arg=$wrapper" \
  cargo build --release --locked --target x86_64-pc-windows-gnu
exe=target/x86_64-pc-windows-gnu/release/postthought.exe
x86_64-w64-mingw32-objdump -p "$exe" | grep -q 'MajorLinkerVersion[[:space:]]*2$' && { echo "The old linker was used; do not ship this build."; exit 1; }
echo "Built: $PWD/$exe"
