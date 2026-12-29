#!/bin/sh
# Prints the build arguments that the repository's Containerfiles take, one NAME=value line each,
# read from the files that pin them:
#
#   AZURE_LINUX_IMAGE  the Azure Linux base image in xtask/ci/azure-linux-image, which the
#                      Containerfiles that build on Azure Linux take
#   RUST_TOOLCHAIN     toolchain.channel in rust-toolchain.toml, which the Containerfiles that
#                      install Rust take
#
# The files come from the checkout that holds this script, or from the checkout that the first
# argument names. The release workflow runs the script from its own revision against an older
# commit, which has both files but not the script.
#
# Pass the output to `podman build --build-arg-file`. The release workflow appends it to
# GITHUB_OUTPUT, which takes the same format. The script fails when either value is missing.
# It uses only the shell, because it runs on hosts and in images that may have no awk or sed.
set -eu

root=${1:-$(dirname "$0")/../..}
toml=$root/rust-toolchain.toml
cr=$(printf '\r')
blank=' 	'

trim() {
    set -- "${1#"${1%%[!$blank]*}"}"
    printf '%s' "${1%"${1##*[!$blank]}"}"
}

nl='
'

# Prints a bare, quoted, or dotted TOML key one part per line, or fails when the key is not one.
key_path() {
    rest=$(trim "$1") path= separator=
    while :; do
        case $rest in
            \"*) quote='"' ;;
            \'*) quote="'" ;;
            *) quote= ;;
        esac
        if [ -n "$quote" ]; then
            rest=${rest#"$quote"}
            case $rest in
                *"$quote"*) ;;
                *) return 1 ;;
            esac
            part=${rest%%"$quote"*}
            case $part in *\\*) return 1 ;; esac
            rest=${rest#*"$quote"}
        else
            case $rest in
                *.*) part=${rest%%.*} rest=.${rest#*.} ;;
                *) part=$rest rest= ;;
            esac
            part=$(trim "$part")
            case $part in '' | *[!A-Za-z0-9_-]*) return 1 ;; esac
        fi
        path=$path$separator$part separator=$nl
        rest=$(trim "$rest")
        case $rest in
            '') printf '%s' "$path" && return 0 ;;
            .*) rest=$(trim "${rest#.}") ;;
            *) return 1 ;;
        esac
    done
}

# The channel is a one-line basic or literal string, as rustup writes it, in the [toolchain]
# table or as the dotted key toolchain.channel, with an optional comment after it. Keys may be
# bare or quoted.
quoted() {
    quote=$1 value=$2
    rest=${value#"$quote"}
    case $rest in
        *"$quote"*) ;;
        *) return 1 ;;
    esac
    string=${rest%%"$quote"*}
    after=$(trim "${rest#*"$quote"}")
    case $string in *\\*) return 1 ;; esac
    case $after in '' | '#'*) printf '%s' "$string" ;; *) return 1 ;; esac
}

channel=
table=
while IFS= read -r line || [ -n "$line" ]; do
    line=$(trim "${line%"$cr"}")
    case $line in
        '[['*)
            table=' array'
            continue
            ;;
        '['*)
            table=${line#\[}
            table=$(key_path "${table%%]*}") || table=' invalid'
            continue
            ;;
        *=*) ;;
        *) continue ;;
    esac
    key=$(key_path "${line%%=*}") || continue
    [ -z "$table" ] || key=$table$nl$key
    [ "$key" = "toolchain${nl}channel" ] || continue
    value=$(trim "${line#*=}")
    case $value in
        \"*) channel=$(quoted '"' "$value") || channel= ;;
        \'*) channel=$(quoted "'" "$value") || channel= ;;
        *) channel= ;;
    esac
    if [ -z "$channel" ]; then
        echo "$toml: toolchain.channel is not a one-line string: $value" >&2
        exit 1
    fi
done < "$toml"

image=
IFS= read -r image < "$root/xtask/ci/azure-linux-image" || true
image=$(trim "${image%"$cr"}")
if [ -z "$image" ]; then
    echo "$root/xtask/ci/azure-linux-image names no image" >&2
    exit 1
fi
if [ -z "$channel" ]; then
    echo "$toml sets no toolchain.channel" >&2
    exit 1
fi
printf 'AZURE_LINUX_IMAGE=%s\nRUST_TOOLCHAIN=%s\n' "$image" "$channel"
