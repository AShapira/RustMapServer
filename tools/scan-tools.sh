#!/bin/sh
# Reproduce the CI scanner versions locally on Linux amd64.
set -eu
mkdir -p "$1"
cd "$1"
install_scanner() {
    tool=$1 version=$2 digest=$3
    file=${tool}_${version}_linux_amd64.tar.gz
    curl -fsSL --retry 3 -o "$file" "https://github.com/anchore/$tool/releases/download/v$version/$file"
    echo "$digest  $file" | sha256sum -c -
    tar xzf "$file" "$tool"
}
install_scanner syft 1.58.0 8bf6b1b9f1cd0b9eaca595f8f4b45f5d2815850a5b0f78d31fac0023772d24e8
install_scanner grype 0.124.0 eac3d7bfde660dcf286c32da3e470e1dd957fe5fe31bf4b32967587b35fb28fe
