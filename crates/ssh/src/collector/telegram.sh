#!/bin/sh
# Veyra Telegram v1
set -eu
policy=0
http_port=#@VEYRA_PORT@
job_check=#@VEYRA_JOB@
english=#@VEYRA_EN@
umask 077
export PATH=/usr/bin:/bin LC_ALL=C
exec 7<.
flock -w 4 7
for f in config state; do
    [ ! -L "$f" ] && { [ ! -e "$f" ] || [ -f "$f" ]; } || exit 1
done
[ "$(stat -c %a config)" = 600 ]
{
    IFS= read -r token
    IFS= read -r chat
    IFS= read -r label
} <config
send() {
    # Never place the bot token, chat or message on the command line.
    {
        printf 'url = "https://api.telegram.org/bot%s/sendMessage"\n' "$token"
        printf 'data-urlencode = "chat_id=%s"\n' "$chat"
        printf 'data-urlencode = "text=Veyra · %s\\n%s"\n' "$label" "$1"
        printf '%s\n' 'data-urlencode = "link_preview_options={\"is_disabled\":true}"'
    } | curl -q --silent --fail --proto '=https' --connect-timeout 4 --max-time 10 \
        --max-filesize 32768 --config - 2>/dev/null |
        grep -Eq '^[[:space:]]*\{[[:space:]]*"ok"[[:space:]]*:[[:space:]]*true[[:space:]]*,'
}
case "$token$chat$label" in *'"'*|*'\'*|*'
'*) exit 1;; esac
if [ "$1" = test ]; then
    if [ "$english" = 1 ]; then
        send 'Test notification. The collector is reachable.'
    else
        send 'Проверка уведомлений. Сборщик доступен.'
    fi
    exit
fi
#@VEYRA_APPS@
now=$(date +%s)
slot=$((now / 300))
seen=0 mask=0 cooldown='0 0 0 0 0 0 0'
if [ -s state ]; then read -r seen mask cooldown <state; fi
[ "$seen" -lt "$slot" ] || exit 0
apps='- - -'
if [ "$http_port" != 0 ] || [ "$job_check" != 0 ]; then
    apps=$(veyra_apps "$http_port" "$job_check") || apps='- - -'
fi
exec 8<..
flock -s -w 4 8
[ -f ../history ] && [ ! -L ../history ] && [ -f ../previous ] && [ ! -L ../previous ]
read -r _ boot _ <../previous
[ "$boot" = "$(cat /proc/sys/kernel/random/boot_id)" ] || exit 0
tmp=$(mktemp .state.XXXXXXXX)
trap 'rm -f -- "$tmp"' EXIT
# Only the detailed policy needs a baseline beyond the last three slots.
msg=$(
    start=$((slot-2))
    if [ "$policy" = 2 ]; then start=$((slot-24)); fi
    while [ "$start" -le "$slot" ]; do
        pos=$((start % 8640))
        n=$((8640-pos))
        if [ "$n" -gt $((slot+1-start)) ]; then n=$((slot+1-start)); fi
        dd if=../history bs=128 skip="$pos" count="$n" status=none
        start=$((start+n))
    done | tr -d '\000' |
    awk -v policy="$policy" -v slot="$slot" -v mask="$mask" -v last="$cooldown" -v state="$tmp" \
        -v port="$http_port" -v job="$job_check" -v seen="$seen" -v apps="$apps" -v en="$english" '
    # Negative counts denote an open incident, -2 is the first good check.
    function check(prev, known, bad, limit, fail, ok) {
        if (seen!=slot-1 || !known) prev=(prev<0 ? -1 : 0)
        if (!known) return prev
        if (prev<0) {
            if (bad) return -1
            if (prev==-1) return -2
            printf "%s%s · %s", out++ ? "\\n" : "", normal, ok
            return 0
        }
        if (!bad) return 0
        if (++prev<limit) return prev
        printf "%s%s", out++ ? "\\n" : "", fail
        return -1
    }
    BEGIN {
        if (policy==1) mask-=mask%2
        normal=en ? "Recovered" : "Норма"
        high_load=en ? "High load" : "Высокая нагрузка"
        spike=en ? "Spike" : "Всплеск"
        drop=en ? "Drop" : "Спад"
        rate=en ? " KiB/s" : " КиБ/с"
        split("CPU RAM / RX TX Read Write", names)
        split("8 2 0.5 65536 65536 65536 65536", floorv)
        split(last, sent)
    }
    NF==8 {
        s=int($1/300000)
        if (s<slot-24 || s>slot) next
        for(i=1;i<=7;i++) v[s,i]=$(i+1)
        if (s==slot) current=1
    }
    END {
        if (!current) exit
        for (i=(policy==1?2:1);i<=(policy==2?7:3);i++) {
            x=v[slot,i]
            if (x=="" || x=="-") continue
            n=0; mean=0; sum=0; kind=""
            for (s=slot-1;s>=slot-(policy==2?24:2);s--) {
                y=v[s,i]
                if (y=="" || y=="-") break
                d=y-mean; mean+=d/++n; sum+=d*(y-mean)
            }
            if (i<=3) {
                bit=2^(i-1); high=int(mask/bit)%2
                if (high && x<85) {kind=normal;mask-=bit}
                else if (high) continue
                else if (x>=90 && n>=2 && v[slot-1,i]>=90 && v[slot-2,i]>=90) {
                    kind=high_load;mask+=bit
                }
            }
            if (policy==2 && kind=="" && n>=11 && slot-sent[i]>=6) {
                delta=x-mean
                if (delta^2 >= 9*sum/n && delta^2 >= floorv[i]^2)
                    kind=delta>0 ? spike : drop
            }
            if (kind!="") {
                sent[i]=slot
                printf "%s%s · %s %.2f%s", out++ ? "\\n" : "", kind,names[i],i<=3?x:x/1024,i<=3?"%":rate
            }
        }
        printf "%d %d", slot,mask > state
        for(i=1;i<=7;i++) printf " %d", sent[i] > state
        split(apps,a)
        if (port) {
            known=(a[1]~/^(0|[1-5][0-9][0-9])$/ && a[2]~/^[0-9]+$/)
            detail=(a[1]==0 ? (en ? "no response" : "нет ответа") : sprintf("%d · %d %s",a[1],a[2],en ? "ms" : "мс"))
            label=sprintf("HTTP :%d/health · %s",port,detail)
            http=check(sent[8]==port ? sent[10] : 0, known, a[1]<200 || a[1]>=300, 3,
                       (en ? "Failure · " : "Сбой · ") label,label)
        }
        if (job) {
            known=(a[3]=="idle" || a[3]~/^[0-9]+$/)
            stale=(a[3]!="idle" && a[3]+0>=600)
            idle=en ? "No active job" : "Нет активной задачи"
            progress=en ? "Job · last progress %d s ago" : "Задача · прогресс %d с назад"
            stalled=en ? "Job · no progress for %d min" : "Задача · нет прогресса %d мин"
            label=(a[3]=="idle" ? idle : sprintf(progress,a[3]))
            task=check(sent[9]==job ? sent[11] : 0, known, stale, 2,
                       sprintf(stalled,int(a[3]/60)),label)
        }
        printf " %d %d %d %d\n",port,job,http,task > state
    }'
)
flock -u 8
[ -s "$tmp" ] || exit 0
if [ -n "$msg" ]; then
    stamp=$(date -u -d "@$((slot*300))" '+%d.%m.%Y %H:%M UTC')
    send "$stamp\\n$msg"
fi
mv -fT "$tmp" state
