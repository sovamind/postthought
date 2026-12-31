#!/bin/sh
# Puts a built program into a package folder with the docs and source.
# Usage: ./package.sh <folder name> <built program>
set -eu
cd "$(dirname "$0")"
dir="dist/$1"
rm -rf "$dir"
mkdir -p "$dir/source"
cp "$2" README.md FAQ.md "$dir/"
cp core/src/default_postthought.json "$dir/postthought.json"
git archive HEAD | tar -x -C "$dir/source"
