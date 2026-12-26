# Veyra application checks. Shared by the SSH client and the Telegram timer.
veyra_apps() (
    export PATH=/usr/bin:/bin LC_ALL=C
    http='- -'
    age=-
    if [ "$1" -gt 0 ] && command -v curl >/dev/null; then
        rc=0
        result=$(curl -q --silent --noproxy '*' --proto '=http' --connect-timeout 1 \
            --max-time 2 --max-filesize 65536 -o /dev/null -w '%{http_code} %{time_total}' \
            "http://127.0.0.1:$1/health") || rc=$?
        case "$rc" in
            0) http=$(printf '%s\n' "$result" | awk '
                NR==1 && NF==2 && $1~/^[1-5][0-9][0-9]$/ && $2~/^[0-2][.][0-9]+$/ {
                    printf "%s %d", $1, int(1000*$2+0.5)
                }') || http='- -'
                [ -n "$http" ] || http='- -' ;;
            7|28|52|55|56) http='0 0' ;;
        esac
    fi
    if [ "$2" = 1 ]; then
        dir=
        if [ "$(id -u)" = 0 ]; then
            dir=/var/lib/veyra-job
        elif [ -n "${HOME:-}" ]; then
            dir="$HOME/.local/state/veyra-job"
        fi
        if [ -n "$dir" ] && [ "$(readlink -f -- "$dir")" = "$dir" ] &&
            [ -f "$dir/status" ] && [ ! -L "$dir/status" ]; then
            age=$(dd if="$dir/status" bs=64 count=1 iflag=nofollow,nonblock status=none |
                tr '\000' '?' | awk -v now="$(date +%s)" '
                $0=="idle" {v="idle"}
                length($0)<=15 && $0~/^busy [1-9][0-9]*$/ && $2<=now {
                    v=sprintf("%.0f",now-$2)
                }
                END {if(NR==1 && length(v)>0) print v; else print "-"}') || age=-
        fi
    fi
    printf '%s %s\n' "$http" "$age"
) 2>/dev/null
