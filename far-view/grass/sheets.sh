#!/usr/bin/env bash
# sheets.sh OUT light today=a.png off=b.png A=c.png B=d.png
# Four panels, two by two (today, off / A, B): a 4x no-smoothing crop sheet and a lower-half sheet.
set -eu
out=$1 light=$2; shift 2
sheet() { # output crop scale pointsize name=file...
  local to=$1 crop=$2 scale=$3 size=$4; shift 4
  local args=() n=0
  args+=("(")
  for pair in "$@"; do
    [ $n = 2 ] && args+=(+append ")" "(")
    args+=("(" "${pair#*=}" -crop "$crop" +repage -scale "$scale" -gravity northwest -fill white -undercolor black
      -pointsize "$size" -annotate +8+8 "${pair%%=*}" -bordercolor white -border 3 ")")
    n=$((n + 1))
  done
  args+=(+append ")" -append)
  magick "${args[@]}" "$to"
}
sheet "$out/crop4x-$light.png" 320x210+0+1120 400% 40 "$@"
sheet "$out/half-$light.png" 960x720+0+720 100% 30 "$@"
