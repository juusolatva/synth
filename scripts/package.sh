#!/bin/sh
# Builds the package of a release (.github/workflows/release.yml): both programs
# for this machine in dist/synth-VERSION-TARGET.tar.gz, with a .sha256 file in
# the format of `sha256sum -c` beside it. Needs cargo-about.
set -eu
cd "$(dirname "$0")/.."

# The newest glibc the programs may need (README, "Installing"): Ubuntu 24.04,
# Debian 13, Fedora 40. What they need depends on where they are built, so it
# could rise unnoticed with a newer runner. Another value is only for a try-out.
baseline=${GLIBC_BASELINE:-2.39}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
target=$(rustc -vV | sed -n 's/^host: //p')
name=synth-$version-$target

# The line tables of the release profile are 100 MB; names of functions stay.
CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --release --locked -p tui -p gui \
    --target "$target"

rm -rf "dist/$name"
mkdir -p "dist/$name"
for program in synth synth-gui; do
    file=${CARGO_TARGET_DIR:-target}/$target/release/$program
    needed=$(objdump -p "$file" | sed -n 's/.* GLIBC_\([0-9][0-9.]*\)$/\1/p' | sort -V | tail -n 1)
    if [ -z "$needed" ]; then
        echo "package.sh: cannot tell which glibc $program needs" >&2
        exit 1
    fi
    if [ "$(printf '%s\n%s\n' "$needed" "$baseline" | sort -V | tail -n 1)" != "$baseline" ]; then
        echo "package.sh: $program needs glibc $needed, newer than $baseline" >&2
        exit 1
    fi
    echo "$program needs glibc $needed"
    cp "$file" "dist/$name/"
done
cp README.md LICENSE "dist/$name/"

# The licences of what is built in: the crates (about.toml says which licences
# are accepted; another one stops here), the fonts of the window version, whose
# files name their authors, and Rust's standard library.
licenses=dist/$name/licenses
mkdir -p "$licenses/fonts"
cargo about generate --workspace --locked --fail --target "$target" \
    -o "$licenses/crates.txt" scripts/licenses.hbs
fonts=$(cargo metadata --format-version 1 --locked | python3 -c '
import json, os, sys
for package in json.load(sys.stdin)["packages"]:
    if package["name"] == "epaint_default_fonts":
        print(os.path.dirname(package["manifest_path"]))')
cp "$fonts"/fonts/*.txt "$licenses/fonts/"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" \
    "$licenses/rust-standard-library.html"
chmod -R u=rwX,go=rX "dist/$name"

cd dist
tar --sort=name --owner=0 --group=0 --numeric-owner -czf "$name.tar.gz" "$name"
rm -rf "$name"
sha256sum "$name.tar.gz" >"$name.tar.gz.sha256"
cat "$name.tar.gz.sha256"
