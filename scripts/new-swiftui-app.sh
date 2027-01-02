#!/bin/zsh
# Creates a SwiftUI app with a threers view in it, for macOS, iOS and
# visionOS, from templates/swiftui-app.
#
#   scripts/new-swiftui-app.sh path/to/my-app [package-name]
#
# The package name defaults to the folder's name. LOCAL=1 depends on this
# checkout of threers instead of the git repository.
set -eu
root=${0:A:h:h}
dest=${1:?usage: scripts/new-swiftui-app.sh path/to/my-app [package-name]}
[[ -e $dest ]] && { echo "$dest already exists"; exit 1; }
name=${2:-${dest:t}}
name=${name:l}
name=${name// /-}
mkdir -p "$dest"
cp -R "$root/templates/swiftui-app/." "$dest/"
sed -i '' "s/^name = \"my-swiftui-app\"/name = \"$name\"/" "$dest/Cargo.toml"
if [[ ${LOCAL:-} == 1 ]]; then
  sed -i '' "s#git = \"https://github.com/eugenehp/threers\"#path = \"$root\"#g" "$dest/Cargo.toml"
fi
echo "created $dest ($name)"
echo "then:  cd $dest && app/build.sh        # or: app/build.sh ios, app/build.sh vision"
