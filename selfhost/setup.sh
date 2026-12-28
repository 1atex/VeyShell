#!/bin/sh
# Linux, Docker Compose v2. No tokens in environment variables or command lines.
set -eu
umask 077
export LC_ALL=C
unset SYNC_HOST
cd "$(dirname "$0")"

die() { echo "$*" >&2; exit 1; }
usage() {
    die "Usage: sh setup.sh <dns-name> | show | rotate | backup /absolute/file.tar | restore /absolute/file.tar"
}
admin() { docker compose run --rm --no-deps -T vault "$1"; }

case "${1:-}" in
    show)
        [ "$#" -eq 1 ] || usage
        [ -t 1 ] || die "Show the private setup code in a terminal only."
        admin show
        ;;
    rotate)
        [ "$#" -eq 1 ] || usage
        admin rotate
        docker compose restart vault
        echo "Creation token rotated. Run sh setup.sh show in a private terminal."
        ;;
    backup|restore)
        [ "$#" -eq 2 ] || usage
        case "$2" in /*) ;; *) usage ;; esac
        tmp=
        if [ "$1" = backup ]; then
            [ ! -e "$2" ] || die "Backup destination already exists."
            tmp=$(mktemp "$2.XXXXXX")
        else
            [ -f "$2" ] || die "Archive missing."
        fi
        trap 'if [ -n "$tmp" ]; then rm -f -- "$tmp"; fi; docker compose start vault >&2' EXIT
        docker compose stop vault
        if [ "$1" = backup ]; then
            admin backup > "$tmp"
            [ -s "$tmp" ] || die "Empty backup."
            ln -T "$tmp" "$2"
        else
            admin restore < "$2" || die "Restore failed. Check the hostname, archive and empty destination."
        fi
        ;;
    *)
        [ "$#" -eq 1 ] || usage
        case "$1" in ''|*[!a-z0-9.-]*|veyshell.tech) usage ;; esac
        printf '%s\n' "$1" | awk -F '[.]' '
            length > 120 || NF < 2 || $NF !~ /[a-z]/ {exit 1}
            {for(i=1;i<=NF;i++) if (!length($i) || length($i)>63 || $i ~ /^-|-$/) exit 1}
        ' || usage
        if [ -e .env ]; then
            [ "$(cat .env)" = "SYNC_HOST=$1" ] || die "Existing installation has different settings. The hostname is bound to the vault keys."
        else
            (set -C; printf 'SYNC_HOST=%s\n' "$1" > .env)
        fi
        docker compose build vault
        admin init
        docker compose up -d
        echo "Check https://$1/healthz for HTTP 204, then run sh setup.sh show in a private terminal."
        ;;
esac
