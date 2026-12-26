#!/usr/bin/env bash
# Veyra · оформление интерактивной оболочки
TARGET=zsh           # zsh | bash
STYLE=lagoon         # lagoon | sage | slate
ACTION=install       # install | remove
BRANCH=1             # 0 отключает вызов Git
COMPLETION=1         # 0 сохраняет прежнее автодополнение
TOOLS=1              # 0 не добавляет vports, vtop, vmk

set -euo pipefail
umask 077
fail() { printf '%s\n' "$1" >&2; exit 1; }
case $TARGET in
    zsh) rc=$HOME/.zshrc
         [[ ${ZDOTDIR:-$HOME} == "$HOME" ]] || fail 'Задан другой ZDOTDIR. Проверьте конфигурацию Zsh.' ;;
    bash) rc=$HOME/.bashrc ;;
    *) fail 'TARGET должен быть zsh или bash.' ;;
esac
[[ $STYLE =~ ^(lagoon|sage|slate)$ && $ACTION =~ ^(install|remove)$ &&
   $BRANCH$COMPLETION$TOOLS =~ ^[01]{3}$ ]] || fail 'Проверьте параметры оформления.'
[[ $HOME == /* && $HOME != / && -d $HOME && -O $HOME ]] || fail 'Проверьте домашний каталог.'
exec 9<"$HOME"
flock -w 3 9 || fail 'Домашний каталог занят.'
[[ ! -L $rc ]] || fail 'Конфигурация является симлинком. Изменений нет.'
tmp=$(mktemp -d "$HOME/.veyra-prompt.XXXXXXXX")
trap 'rm -f -- "$tmp"/{original,base,next,block}; rmdir -- "$tmp"' EXIT
mode=absent
existed=0
if [[ -e $rc ]]; then
    [[ -f $rc && -O $rc && $(stat -c %h -- "$rc") == 1 ]] || fail 'Нужен собственный обычный файл без жёстких ссылок.'
    existed=1
    cat "$rc" > "$tmp/original"
    mode=regular
    if [[ -s $rc && -n $(tail -c1 -- "$rc") ]]; then mode=joined; fi
else
    : > "$tmp/original"
fi
begin='# >>> veyra-prompt-v1 '
end='# <<< veyra-prompt-v1'
seen=$(awk -v start="$begin" -v stop="$end" '
    index($0, start)==1 {
        if (opened || closed) bad=1
        opened=1; kind=substr($0,length(start)+1)
    }
    $0==stop { if (!opened || closed) bad=1; closed=1 }
    END {
        if (bad || opened!=closed || (opened && kind!~/^(absent|regular|joined)$/)) exit 1
        if (opened) print kind
    }
' "$tmp/original") || fail 'Повреждены метки Veyra. Проверьте файл вручную.'
if [[ -n $seen ]]; then
    mode=$seen
    sed '/^# >>> veyra-prompt-v1 /,/^# <<< veyra-prompt-v1$/d' "$tmp/original" > "$tmp/base"
    if [[ $mode == joined && $(tail -n1 -- "$tmp/original") == "$end" &&
          -s $tmp/base && -z $(tail -c1 -- "$tmp/base") ]]; then
        truncate -s -1 "$tmp/base"
    fi
elif [[ $ACTION == remove ]]; then
    printf 'Оформление Veyra уже отключено.\n'
    exit 0
else
    cp -- "$tmp/original" "$tmp/base"
fi

cp -- "$tmp/base" "$tmp/next"
if [[ $ACTION == install ]]; then
    command -v "$TARGET" >/dev/null || fail "Не найден $TARGET. Выберите другую оболочку или установите её вручную."
    if [[ -s $tmp/base && -n $(tail -c1 -- "$tmp/base") ]]; then
        printf '\n' >> "$tmp/next"
    fi
    printf '%s%s\n' "$begin" "$mode" > "$tmp/block"
    cat >> "$tmp/block" <<'COMMON'
if [[ $- == *i* ]]; then
_veyra_label() {
    local rc=$1 ref
    if (( rc )); then printf ' !%s' "$rc"; fi
    if (( _veyra_git )) && command -v git >/dev/null; then
        if ref=$(GIT_OPTIONAL_LOCKS=0 git --no-pager symbolic-ref --quiet --short HEAD 2>/dev/null) &&
           [[ $ref =~ ^[a-zA-Z0-9._/-]+$ ]]; then
            printf ' [%s]' "${ref:0:28}"
        fi
    fi
    return 0
}
vstyle() {
    case ${1-} in
        lagoon) _veyra_a=6; _veyra_b=4 ;;
        sage)   _veyra_a=2; _veyra_b=6 ;;
        slate)  _veyra_a=4; _veyra_b=7 ;;
        *) printf 'vstyle lagoon | sage | slate\n' >&2; return 2 ;;
    esac
    _veyra_style=$1
    if [[ ${TERM-} == *256color* ]]; then
        case $1 in
            lagoon) _veyra_a=116; _veyra_b=110 ;;
            sage)   _veyra_a=151; _veyra_b=109 ;;
            slate)  _veyra_a=110; _veyra_b=145 ;;
        esac
    fi
    if [[ -n ${NO_COLOR-} || ${TERM-dumb} == dumb ]]; then
        _veyra_a=0
    fi
    _veyra_prompt
}
COMMON
    printf '_veyra_git=%s\n' "$BRANCH" >> "$tmp/block"
    if [[ $TOOLS == 1 ]]; then
        cat >> "$tmp/block" <<'TOOLS'
vports() { command ss -lntu; }
vtop() { command ps -eo pid,user,pcpu,pmem,comm --sort=-pcpu | command sed -n '1,16p'; }
vmk() { [[ $# == 1 && -n $1 ]] && command mkdir -p -- "$1" && builtin cd -- "$1"; }
TOOLS
    fi
    if [[ $TARGET == zsh ]]; then
        cat >> "$tmp/block" <<'ZSH'
setopt prompt_percent hist_ignore_dups hist_ignore_space hist_find_no_dups
_veyra_prompt() {
    local rc=$? a='' b='' reset='' tag
    tag=$(_veyra_label "$rc")
    if (( _veyra_a )); then
        a="%F{$_veyra_a}"; b="%F{$_veyra_b}"; reset='%f'
    fi
    case $_veyra_style in
        lagoon) PROMPT="$a%n@%m$reset  $b%2~$reset$tag"$'\n'"$a%#$reset " ;;
        sage)   PROMPT="$a%m$reset  $b%1~$reset$tag %# " ;;
        slate)  PROMPT="$b%D{%H:%M}$reset  $a%n@%m$reset  %2~$tag %# " ;;
    esac
    RPROMPT=''
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _veyra_prompt
ZSH
        if [[ $COMPLETION == 1 ]]; then
            cat >> "$tmp/block" <<'COMP'
if (( ! $+functions[compdef] )); then
    autoload -Uz compinit
    compinit -i -D
fi
zstyle ':completion:*' menu select
zstyle ':completion:*' matcher-list '' 'm:{a-zA-Z}={A-Za-z}'
COMP
        fi
    else
        cat >> "$tmp/block" <<'BASH'
case :${HISTCONTROL-}: in
    *:ignoreboth:*) ;;
    *) HISTCONTROL=${HISTCONTROL:+$HISTCONTROL:}ignoreboth ;;
esac
_veyra_prompt() {
    local a='' b='' reset='' tag=''
    if (( _veyra_a > 7 )); then
        a='\[\e[38;5;'$_veyra_a'm\]'; b='\[\e[38;5;'$_veyra_b'm\]'; reset='\[\e[0m\]'
    elif (( _veyra_a )); then
        a='\[\e[3'$_veyra_a'm\]'; b='\[\e[3'$_veyra_b'm\]'; reset='\[\e[0m\]'
    fi
    if shopt -q promptvars; then tag='$(_veyra_label "$?")'; fi
    case $_veyra_style in
        lagoon) PS1="$a"'\u@\h'"$reset  $b"'\w'"$reset$tag"'\n'"$a"'\$'"$reset " ;;
        sage)   PS1="$a"'\h'"$reset  $b"'\W'"$reset$tag "'\$ ' ;;
        slate)  PS1="$b"'\A'"$reset  $a"'\u@\h'"$reset  "'\w'"$tag "'\$ ' ;;
    esac
}
BASH
        if [[ $COMPLETION == 1 ]]; then
            printf '%s\n' "bind 'set completion-ignore-case on'" "bind 'set show-all-if-ambiguous on'" >> "$tmp/block"
        fi
    fi
    printf 'vstyle %s\nfi\n%s\n' "$STYLE" "$end" >> "$tmp/block"
    "$TARGET" -fn "$tmp/block" </dev/null
    cat "$tmp/block" >> "$tmp/next"
fi

if cmp -s "$tmp/next" "$tmp/original"; then
    printf 'Конфигурация уже актуальна.\n'
    exit 0
fi
if (( existed )); then
    [[ -f $rc && ! -L $rc ]] || fail 'Путь изменился. Операция отменена.'
    backup=$(mktemp "$rc.veyra.XXXXXXXX")
    cat "$tmp/original" > "$backup"
    printf 'Резервная копия · %s\n' "$backup"
    cmp -s -- "$tmp/original" "$rc" || fail 'Файл изменился. Повторите после проверки.'
fi
if (( ! existed )); then
    ln -T -- "$tmp/next" "$rc" || fail 'Файл уже существует. Проверьте конфигурацию.'
elif [[ $ACTION == remove && $mode == absent && ! -s $tmp/next ]]; then
    rm -- "$rc"
else
    mv -fT -- "$tmp/next" "$rc"
fi
printf 'Готово · %s. Проверьте в новом сеансе %s.\n' "$rc" "$TARGET"
