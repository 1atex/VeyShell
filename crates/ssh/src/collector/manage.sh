# Veyra collector manager v1
set -eu
umask 077
export PATH=/usr/bin:/bin LC_ALL=C
fail() { echo "VCERR $1" >&2; exit 1; }
action=$1
since=$2
case "$action" in install|status|sync|remove|telegram|tgrules|tgtest|tgoff) ;; *) fail usage;; esac
case "$since" in ''|0?*|*[!0-9]*|??????????????*) fail usage;; esac
for cmd in awk date dd df flock mktemp sed stat systemctl tr; do command -v "$cmd" >/dev/null || fail unsupported; done
uid=$(id -u)
name=veyra-collector
if [ "$uid" = 0 ]; then
    scope=system
    units=/etc/systemd/system
    data=/var/lib/$name
    work=$data
    ctl() { systemctl "$@"; }
else
    scope=user
    units=$HOME/.config/systemd/user
    data=$HOME/.local/state/$name
    work=%h/.local/state/$name
    export XDG_RUNTIME_DIR=/run/user/$uid
    ctl() { systemctl --user "$@"; }
fi
service=$units/$name.service
timer=$units/$name.timer
link=$units/timers.target.wants/$name.timer
exists() { [ -e "$1" ] || [ -L "$1" ]; }
owner() {
    [ ! -L "$1" ] && [ "$(stat -c %u "$1")" = "$uid" ]
}
owned() {
    [ -f "$1" ] && owner "$1" && grep -qxF '# Veyra collector v1' "$1"
}
state=absent
latest=0
alert=off
emit() {
    printf 'VC1 %s %s %s' "$state" "$scope" "$latest"
    if [ "$alert" != off ]; then
        printf ' %s' "$alert"
        awk -F= '/^policy=[012]$/ { p=$2; have=1 }
            /^http_port=[0-9]+$/ { port=$2; hp=1 }
            /^job_check=[01]$/ { job=$2; hj=1 }
            END { if (have) printf " %s",p; if (have && hp && hj) printf " %s %s",port,job }' "$tg/notify.sh"
    fi
    echo
}
if [ "$action" = install ] && [ "$scope" = user ]; then
    [ "$(loginctl show-user "$uid" -p Linger --value 2>/dev/null)" = yes ] || fail linger
    mkdir -p "$units"
fi
if [ -d "$units" ]; then
    exec 9<"$units"
    flock -w 4 9 || fail busy
elif [ "$action" = install ]; then
    fail unsupported
fi
if exists "$data"; then
    [ -d "$data" ] && owner "$data" && [ "$(stat -c %a "$data")" = 700 ] &&
        owned "$data/sample.sh" && owned "$service" && owned "$timer" || fail conflict
    for f in history previous; do
        if exists "$data/$f"; then
            [ -f "$data/$f" ] && owner "$data/$f" || fail conflict
        fi
    done
    if exists "$link"; then
        [ -L "$link" ] && [ "$link" -ef "$timer" ] || fail conflict
    fi
    state=inactive
else
    for f in "$service" "$timer" "$link"; do
        if exists "$f"; then fail conflict; fi
    done
    case "$action" in telegram|tgrules|tgtest) fail missing;; esac
    if [ "$action" != install ]; then emit; echo END; exit; fi
fi
ctl show -p Version >/dev/null 2>&1 || fail unsupported
tg=$data/telegram
tgunit=$units/veyra-telegram
tglink=$units/timers.target.wants/veyra-telegram.timer
tg_owned() {
    [ -f "$1" ] && owner "$1" && grep -qxF '# Veyra Telegram v1' "$1"
}
if exists "$tg"; then
    [ -d "$tg" ] && owner "$tg" && [ "$(stat -c %a "$tg")" = 700 ] &&
        tg_owned "$tg/notify.sh" && tg_owned "$tgunit.service" && tg_owned "$tgunit.timer" &&
        [ -f "$tg/config" ] && owner "$tg/config" && [ "$(stat -c %a "$tg/config")" = 600 ] || fail conflict
    if exists "$tg/state"; then [ -f "$tg/state" ] && owner "$tg/state" || fail conflict; fi
    if exists "$tglink"; then [ -L "$tglink" ] && [ "$tglink" -ef "$tgunit.timer" ] || fail conflict; fi
    alert=on
else
    for f in "$tgunit.service" "$tgunit.timer" "$tglink"; do
        if exists "$f"; then fail conflict; fi
    done
fi
update_rules() (
    tmp=$(mktemp "$tg/.rules.XXXXXXXX")
    trap 'rm -f -- "$tmp"' EXIT
    sed "s/^policy=0$/policy=$since/" > "$tmp" <<'VEYRA_END_TELEGRAM'
#@VEYRA_TELEGRAM@
VEYRA_END_TELEGRAM
    tg_owned "$tmp" && grep -qxF "policy=$since" "$tmp" || fail failed
    mv -fT "$tmp" "$tg/notify.sh"
)
case "$action" in
    telegram|tgrules) case "$since" in 0|1|2) ;; *) fail format;; esac;;
esac
if [ "$action" = tgrules ]; then
    [ "$alert" = on ] || fail missing
    exec 7<"$tg"
    flock -w 4 7 || fail busy
    update_rules
    flock -u 7
elif [ "$action" = telegram ]; then
    command -v curl >/dev/null || fail curl
    IFS= read -r token <&3 && IFS= read -r chat <&3 && IFS= read -r label <&3 || fail format
    exec 3<&-
    printf '%s\n' "$token" | grep -Eq '^[1-9][0-9]{0,15}:[A-Za-z0-9_-]{20,128}$' || fail format
    printf '%s\n' "$chat" | grep -Eq '^-?[1-9][0-9]{0,15}$' || fail format
    [ -n "$label" ] && [ "$(printf %s "$label" | wc -c)" -le 192 ] || fail format
    case "$label" in *'"'*|*'\'*) fail format;; esac
    if printf %s "$label" | grep -q '[[:cntrl:]]'; then fail format; fi
    if [ "$alert" = off ]; then
        for type in service timer; do
            load=$(ctl show "veyra-telegram.$type" -p LoadState --value 2>/dev/null || :)
            [ "$load" = not-found ] || fail conflict
        done
        mkdir "$tg" || fail conflict
        rollback_tg() {
            ctl disable --now veyra-telegram.timer >/dev/null 2>&1 || :
            if tg_owned "$tgunit.service"; then rm -f "$tgunit.service"; fi
            if tg_owned "$tgunit.timer"; then rm -f "$tgunit.timer"; fi
            rm -f "$tg/notify.sh" "$tg/config" "$tg/state"
            rmdir "$tg" || :
            ctl daemon-reload || :
        }
        trap rollback_tg EXIT
        (set -C; cat > "$tgunit.service" <<EOF
# Veyra Telegram v1
[Unit]
Description=Veyra Telegram notification

[Service]
Type=oneshot
WorkingDirectory=$work/telegram
ExecStart=/bin/sh ./notify.sh check
TimeoutStartSec=25
NoNewPrivileges=yes
UMask=0077
Nice=10
EOF
        )
        if [ "$scope" = system ]; then
            cat >> "$tgunit.service" <<EOF
ProtectHome=yes
ProtectSystem=strict
ReadWritePaths=$work/telegram
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6
EOF
        fi
        (set -C; cat > "$tgunit.timer" <<EOF
# Veyra Telegram v1
[Unit]
Description=Check Veyra metrics after each sample

[Timer]
OnCalendar=*-*-* *:00/5:45 UTC
AccuracySec=5s

[Install]
WantedBy=timers.target
EOF
        )
        chmod 644 "$tgunit.service" "$tgunit.timer"
        ctl daemon-reload || fail failed
    fi
    (
        exec 7<"$tg"
        flock -w 4 7 || fail busy
        tmp=$(mktemp "$tg/.config.XXXXXXXX")
        trap 'rm -f -- "$tmp"' EXIT
        printf '%s\n%s\n%s\n' "$token" "$chat" "$label" >"$tmp"
        update_rules
        ctl enable --now veyra-telegram.timer >/dev/null 2>&1 || fail failed
        mv -fT "$tmp" "$tg/config"
        rm -f "$tg/state"
    )
    unset token chat label
    trap - EXIT
    alert=on
elif [ "$action" = tgtest ]; then
    [ "$alert" = on ] || fail missing
    (cd "$tg" && sh ./notify.sh test) >/dev/null 2>&1 || fail send
elif [ "$alert" = on ] && { [ "$action" = tgoff ] || [ "$action" = remove ]; }; then
    ctl disable --now veyra-telegram.timer >/dev/null 2>&1 && ctl stop veyra-telegram.service || fail failed
    rm -f "$tgunit.timer" "$tgunit.service" "$tg/notify.sh" "$tg/config" "$tg/state"
    ctl daemon-reload || fail failed
    rmdir "$tg" || fail conflict
    alert=off
fi
if [ "$alert" = on ] && { ! ctl is-enabled --quiet veyra-telegram.timer ||
    ! ctl is-active --quiet veyra-telegram.timer || ctl is-failed --quiet veyra-telegram.service; }; then
    alert=error
fi
if [ "$action" = install ]; then
    if [ "$state" = absent ]; then
        for type in service timer; do
            load=$(ctl show "$name.$type" -p LoadState --value 2>/dev/null || :)
            [ "$load" = not-found ] || fail conflict
        done
        mkdir -p "$(dirname "$data")"
        mkdir "$data" || fail conflict
        rollback() {
            ctl disable --now "$name.timer" >/dev/null 2>&1 || :
            ctl stop "$name.service" >/dev/null 2>&1 || :
            if owned "$service"; then rm -f "$service"; fi
            if owned "$timer"; then rm -f "$timer"; fi
            rm -f "$data/sample.sh" "$data/previous" "$data/history"
            rmdir "$data" || :
            ctl daemon-reload || :
        }
        trap rollback EXIT
        cat > "$data/sample.sh" <<'VEYRA_END_SAMPLE'
#@VEYRA_SAMPLE@
VEYRA_END_SAMPLE
        owned "$data/sample.sh" || fail failed
        (set -C; cat > "$service" <<EOF
# Veyra collector v1
[Unit]
Description=Veyra resource sample

[Service]
Type=oneshot
WorkingDirectory=$work
ExecStart=/bin/sh ./sample.sh
TimeoutStartSec=20
NoNewPrivileges=yes
UMask=0077
Nice=10
EOF
        )
        if [ "$scope" = system ]; then
            cat >> "$service" <<EOF
ProtectSystem=strict
ProtectHome=yes
ReadWritePaths=$work
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX
EOF
        fi
        (set -C; cat > "$timer" <<EOF
# Veyra collector v1
[Unit]
Description=Veyra five-minute sampling

[Timer]
OnCalendar=*-*-* *:00/5:00 UTC
AccuracySec=5s

[Install]
WantedBy=timers.target
EOF
        )
        chmod 644 "$timer" "$service"
        ctl daemon-reload || fail failed
    fi
    ctl enable --now "$name.timer" >/dev/null 2>&1 &&
        ctl start "$name.service" >/dev/null 2>&1 || fail failed
    trap - EXIT
elif [ "$action" = remove ]; then
    ctl disable --now "$name.timer" >/dev/null 2>&1 && ctl stop "$name.service" || fail failed
    rm -f "$timer" "$service" "$data/sample.sh" "$data/previous" "$data/history"
    ctl daemon-reload || fail failed
    rmdir "$data" || fail conflict
    state=absent
    emit
    echo END
    exit
fi
if ctl is-active --quiet "$name.timer" && ctl is-enabled --quiet "$name.timer" &&
   ! ctl is-failed --quiet "$name.service"; then state=active; fi
exec 8<"$data"
flock -s -w 4 8 || fail busy
if [ -s "$data/previous" ]; then
    read -r sec rest <"$data/previous"
    case "$sec" in ''|*[!0-9]*|???????????*) fail failed;; esac
    end=$(($(date +%s) / 300 + 1))
    if [ $((sec / 300)) -ge $((end - 8640)) ]; then latest=$((sec * 1000)); fi
fi
emit
if [ "$action" = sync ] && [ "$latest" -gt "$since" ]; then
    start=$((end - 8640))
    if [ $((since / 300000)) -gt "$start" ]; then start=$((since / 300000)); fi
    while [ "$start" -lt "$end" ]; do
        pos=$((start % 8640))
        count=$((8640 - pos))
        if [ "$count" -gt $((end-start)) ]; then count=$((end-start)); fi
        dd if="$data/history" bs=128 skip="$pos" count="$count" status=none |
            tr -d '\000' |
            awk -v since="$since" -v start="$start" -v count="$count" -v last="$latest" '
                NF==8 && $1>since && $1<=last && int($1/300000)>=start && int($1/300000)<start+count {
                    print $1,$2,$3,$4,$5,$6,$7,$8
                }'
        start=$((start + count))
    done
fi
echo END
