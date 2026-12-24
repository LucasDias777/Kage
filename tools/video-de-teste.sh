#!/usr/bin/env bash
# Vídeo para a sonda da volta da pausa (crates/kage-engine/src/resume_probe.rs): grade fixa, borda
# vermelha e o número do quadro em 10 blocos (branco = 1). Precisa do ffmpeg.
# Uso: tools/video-de-teste.sh 3840 2160 60 saida.mp4
set -euo pipefail
w=$1 h=$2 fps=$3 out=$4
bits=""
for k in 0 1 2 3 4 5 6 7 8 9; do
  bits+=",drawbox=x=iw*(0.10+0.08*$k):y=ih*0.45:w=iw*0.06:h=ih*0.10:color=white:t=fill:enable='gte(mod(floor(n/$((1 << k))),2),1)'"
done
ffmpeg -v error -y -f lavfi -i "color=c=0x202020:s=${w}x${h}:r=$fps:d=12" \
  -vf "drawgrid=w=iw/16:h=ih/9:t=4:c=0x909090,drawbox=x=0:y=0:w=iw:h=ih:color=red:t=6,drawbox=x=iw*0.08:y=ih*0.43:w=iw*0.84:h=ih*0.14:color=black:t=fill$bits" \
  -c:v libx264 -preset veryfast -crf 16 -g 250 -pix_fmt yuv420p "$out"
