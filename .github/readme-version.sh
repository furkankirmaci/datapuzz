#!/bin/sh
# Puts a version such as 0.2.1 into the README: in the introduction, and in the example for GitHub Actions.
# The version of the file format is another one, and stays.
set -eu
v=$1
sed -e "s/Experimental, version [0-9][0-9A-Za-z.+-]*\./Experimental, version $v./" \
    -e "s/datapuzz@v[0-9][0-9A-Za-z.+-]*/datapuzz@v$v/" README.md > README.new
mv README.new README.md
# Fail if the sentences were reworded, so that nobody ships an old version unnoticed
grep -qF "Experimental, version $v." README.md
grep -qF "datapuzz@v$v" README.md
