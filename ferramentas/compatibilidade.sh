#!/bin/bash
# Renderiza todas as cenas de uma pasta do Workshop e escreve um relatório.
# Uso: ferramentas/compatibilidade.sh PASTA_431960 SAIDA [caminho do vivaz]
# Com ffmpeg instalado, também monta comparações com a prévia de cada item.
set -u
export DIR=$1 OUT=$(realpath -m "$2") VIVAZ=${3:-vivaz} LP_NUM_THREADS=2
T=$(mktemp -d); export T; trap 'rm -rf "$T"' EXIT
mkdir -p "$OUT/logs" "$OUT/comparacoes"
one() {
  i=$1
  RUST_LOG=vivaz=info,warn timeout 60 "$VIVAZ" render "$DIR/$i" -o "$T/$i.png" --size 640x360 --time 2 > "$OUT/logs/$i.log" 2>&1
  echo $? > "$T/$i.rc"
  sed -i '/MESA/d; s/^\[[^ ]* /[/' "$OUT/logs/$i.log"
  p=$(ls "$DIR/$i"/preview.* 2>/dev/null | head -1)
  if [ -f "$T/$i.png" ] && [ -n "$p" ] && command -v ffmpeg > /dev/null; then
    ffmpeg -v error -y -i "$p" -i "$T/$i.png" -filter_complex "[0]scale=360:360:force_original_aspect_ratio=increase,crop=360:360[a];[a][1]hstack" -frames:v 1 "$OUT/comparacoes/$i.jpg" < /dev/null 2> /dev/null
  fi
}
export -f one
mapfile -t ids < <(cd "$DIR" && ls -d */ | tr -d / | while read -r d; do [ -f "$d/scene.pkg" ] && echo "$d"; done)
printf '%s\n' "${ids[@]}" | xargs -P 8 -I{} bash -c 'one {}'
ok=0; full=0; rows=""
for i in "${ids[@]}"; do
  rc=$(cat "$T/$i.rc"); n=$(grep -c WARN "$OUT/logs/$i.log")
  title=$(grep -m1 -oP '^\s*"title"\s*:\s*"\K([^"\\]|\\.)*' "$DIR/$i/project.json" | tr '|' '/')
  if [ "$rc" = 0 ]; then ok=$((ok+1)); s="renderizada"; [ "$n" = 0 ] && { full=$((full+1)); s="completa"; }; else s="falhou"; fi
  why=$(grep WARN "$OUT/logs/$i.log" | grep -oP '(efeito|objeto|malha|partículas) .*?(ignorado|desativado|:)' | sed 's/ ignorado//; s/|/\//g' | sort -u | head -4 | paste -sd';')
  rows+="| $i | $title | $s | ${why:-} |"$'\n'
done
{
  echo "# Compatibilidade com cenas do Wallpaper Engine"; echo
  echo "Gerado em $(date '+%d/%m/%Y %H:%M') por \`ferramentas/compatibilidade.sh\` com $("$VIVAZ" --version)."; echo
  echo "- Cenas testadas: ${#ids[@]}"; echo "- Renderizadas: $ok"; echo "- Sem nenhum recurso ignorado: $full"; echo
  echo "\"Completa\" significa que nenhum objeto ou efeito foi descartado; não garante imagem idêntica à do original."; echo
  echo "| Item | Título | Resultado | Ignorado |"; echo "| --- | --- | --- | --- |"; printf '%s' "$rows"
} > "$OUT/compatibilidade.md"
echo "${#ids[@]} cenas, $ok renderizadas, $full completas"
