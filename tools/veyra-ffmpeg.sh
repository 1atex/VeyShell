#!/usr/bin/env bash
# One job at a time. FFmpeg stdout is reserved for its progress protocol.
set -u
if (( $# == 0 )); then
    echo "Usage: bash veyra-ffmpeg.sh <ffmpeg arguments for file output>" >&2
    exit 2
fi
if (( EUID == 0 )); then
    dir=/var/lib/veyra-job
else
    dir=$HOME/.local/state/veyra-job
fi

publish() (
    set -e
    umask 077
    mkdir -p -- "$dir"
    [[ $(readlink -f -- "$dir") == "$dir" ]] || exit 1
    tmp=$(mktemp "$dir/.status.XXXXXXXX")
    trap 'rm -f -- "$tmp"' EXIT
    printf '%s\n' "$1" >"$tmp"
    mv -fT -- "$tmp" "$dir/status"
)

busy() {
    publish "busy $(date +%s)" || echo "Veyra: cannot update job status" >&2
}

busy
ffmpeg -nostats -progress pipe:1 "$@" | (
    last=0
    sent=$SECONDS
    while IFS='=' read -r name value; do
        value=${value%$'\r'}
        if [[ $name == out_time_us && $value =~ ^[0-9]{1,18}$ ]] &&
           (( 10#$value > last )); then
            last=$((10#$value))
            if (( SECONDS - sent >= 15 )); then
                sent=$SECONDS
                busy
            fi
        fi
    done
)
status=${PIPESTATUS[0]}
publish idle || echo "Veyra: cannot clear job status" >&2
exit "$status"
