#!/usr/bin/env bash
# Puts datapuzz into a folder for the GitHub action: install-action.sh ACTION_FOLDER TARGET_FOLDER
# If the action is used as furkankirmaci/datapuzz@v1.2.3, it downloads the program of that release. For any other
# revision, such as a commit or a branch, and in a fork, only the source is sure to be the right one. So it builds that.
set -euo pipefail
source=${1//\\//}
target=${2//\\//}
source=${source%/}
mkdir -p "$target"

build() {
  echo "Building datapuzz from its source: $1"
  # Not in the checked project, whose settings for cargo must not count here.
  cd "$source"
  cargo install --locked --quiet --path . --root "$target/build"
  mv "$target"/build/bin/datapuzz* "$target/"
  exit 0
}

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$source/Cargo.toml" | head -n 1)
# GitHub puts an action into .../OWNER/REPOSITORY/REVISION.
case $source in
  */furkankirmaci/datapuzz/v"$version") ;;
  *) build "this is not the tag of a release" ;;
esac
case ${RUNNER_OS:-}-${RUNNER_ARCH:-} in
  Linux-X64) file=datapuzz-x86_64-unknown-linux-musl.tar.gz ;;
  Windows-X64) file=datapuzz-x86_64-pc-windows-msvc.zip ;;
  macOS-ARM64) file=datapuzz-aarch64-apple-darwin.tar.gz ;;
  *) build "there is no program for ${RUNNER_OS:-?} ${RUNNER_ARCH:-?}" ;;
esac

# In the folder, because tar takes a name such as D:/x for another computer.
mkdir -p "$target/download"
cd "$target/download"
url=https://github.com/furkankirmaci/datapuzz/releases/download/v$version
for name in "$file" SHA256SUMS; do
  curl --fail --silent --show-error --location --proto '=https' --retry 3 --max-time 120 --output "$name" "$url/$name" ||
    build "the download of $name failed"
done
want=$(awk -v name="$file" '$2 == name || $2 == "*" name { print $1 }' SHA256SUMS)
if command -v sha256sum >/dev/null; then got=$(sha256sum < "$file"); else got=$(shasum -a 256 < "$file"); fi
got=${got%% *}
if [ -z "$want" ] || [ "$want" != "$got" ]; then
  echo "::error::$file of release v$version does not fit its checksum in SHA256SUMS"
  exit 1
fi
case $file in
  # The tar of Windows itself. It knows zip, which the one of Git does not, and unzip is not on every computer.
  *.zip) "${SYSTEMROOT//\\//}/System32/tar.exe" -xf "$file" ;;
  *) tar -xzf "$file" ;;
esac
mv datapuzz datapuzz.exe "$target/" 2>/dev/null || [ -e "$target/datapuzz" ] || [ -e "$target/datapuzz.exe" ]
echo "Downloaded datapuzz $version"
