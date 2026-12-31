#!/bin/sh
# Puts a built program into a package folder with the docs and source.
# Usage: ./package.sh <folder name> <built program>
set -eu
cd "$(dirname "$0")"
dir="dist/$1"
rm -rf "$dir"
mkdir -p "$dir/source"
cp "$2" README.md FAQ.md LICENSE "$dir/"
# A sample only: with no postthought.json the program opens the setup wizard.
cp core/src/default_postthought.json "$dir/postthought.json.sample"
git archive HEAD | tar -x -C "$dir/source"
