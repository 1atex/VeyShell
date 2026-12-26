# Veyra: use only a unique controlling PTY owned by this SSH connection.
exec /bin/sh -s -- "$PPID" <<'VEYRA_CWD'
set -eu
export LC_ALL=C
parent=$1
tty=
for pid in $(cat "/proc/$parent/task/$parent/children"); do
    [ "$pid" = "$$" ] && continue
    stat=$(cat "/proc/$pid/stat" 2>/dev/null) || continue
    set -- ${stat##*) }
    [ "$2" = "$parent" ] && [ "$4" = "$pid" ] && [ "$5" -gt 0 ] || continue
    [ -z "$tty" ] || exit 1
    tty=$pid
    foreground=$6
    group=$3
done
[ -n "$tty" ] || exit 1
if [ "$group" != "$foreground" ]; then
    echo VCD_BUSY
else
    printf 'VCD1 '
    readlink "/proc/$tty/cwd"
fi
VEYRA_CWD
