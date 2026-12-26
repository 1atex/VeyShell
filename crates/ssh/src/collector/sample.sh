#!/bin/sh
# Veyra collector v1
set -eu
umask 077
export PATH=/usr/bin:/bin LC_ALL=C
exec 8<.
flock -w 4 8
for file in history previous; do
    [ ! -L "$file" ] && { [ ! -e "$file" ] || [ -f "$file" ]; } || exit 1
done
read -r boot </proc/sys/kernel/random/boot_id
now=$(date +%s)
slot=$((now / 300))
old=0 prior_boot= prior=
if [ -s previous ]; then
    read -r old prior_boot prior <previous
    [ "$slot" -ne $((old / 300)) ] || exit 0
fi
metrics=$(
#@VEYRA_METRICS@
)
row=$(printf '%s\n' "$metrics" | awk -v t="$now" -v prev="$prior" -v boot="$boot" -v last="$prior_boot" '
function pct(a,b) { return b>0 && a>=0 && a<=b ? sprintf("%.4f",100*a/b) : "-" }
$1=="V1" && NF==18 && $9>0 && $10<=$9 {
    n=split(prev,p)
    dt=$2-p[2]
    cont=(n==18 && boot==last && dt>0 && dt<=450)
    cpu=(cont && $3==p[3] ? pct($7-p[7],$8-p[8]) : "-")
    printf "%s000 %s %s %s", t,cpu,pct($9-$10,$9),pct($14,$13)
    for (i=15; i<=18; i++) {
        rate=(cont && p[i]>=0 && $i>=p[i] ? sprintf("%.9g",($i-p[i])/dt) : "-")
        printf " %s",rate
    }
    ok=1
}
END {if (!ok) exit 1}')
# One fixed 128-byte slot per five minutes. No daily compaction or full-file rewrite.
[ "${#row}" -lt 128 ]
printf '%-127s\n' "$row" | dd of=history bs=128 seek=$((slot % 8640)) conv=notrunc status=none
tmp=$(mktemp .last.XXXXXXXX)
trap 'rm -f -- "$tmp"' EXIT
printf '%s %s %s\n' "$now" "$boot" "$metrics" > "$tmp"
mv -fT "$tmp" previous
