#!/bin/sh
# Container entrypoint, compatible with the linuxserver/sonarr and hotio/sonarr
# images:
#
#   PUID / PGID  uid / gid to run as (default: the owner of an existing
#                /config, else 1000 / 1000)
#   UMASK        umask for files Sonarr creates (default 022)
#   TZ           time zone, e.g. Europe/London (default Etc/UTC)
#   FILE__NAME   path to a file whose contents become NAME (Docker secrets)
#
# Started as root (the default) it remaps the `abc` user to PUID/PGID, makes
# sure /config belongs to it, and drops privileges. Started with `--user`, it
# runs the command as that user and leaves ownership alone.
set -eu

log() {
    printf '[entrypoint] %s\n' "$*" >&2
}

is_uint() {
    case "$1" in
        '' | *[!0-9]*) return 1 ;;
        *) return 0 ;;
    esac
}

CONFIG_DIR=/config

# --- FILE__ secrets ----------------------------------------------------------
# As in the linuxserver and hotio images: FILE__NAME=/path/to/file sets NAME
# to the contents of that file (e.g. FILE__SONARR__AUTH__APIKEY=/run/secrets/key).
# A single trailing newline is dropped, as `$(cat ...)` would.
for file_var in $(env | sed -n 's/^\(FILE__[A-Za-z0-9_]*\)=.*/\1/p'); do
    name="${file_var#FILE__}"
    case "$name" in
        '' | [0-9]*) continue ;;
    esac
    eval "secret_file=\"\${$file_var}\""
    if [ -f "$secret_file" ] && [ -r "$secret_file" ]; then
        value="$(cat "$secret_file"; printf x)"
        value="${value%x}"
        value="${value%
}"
        export "$name=$value"
        log "$name set from $file_var"
    else
        log "cannot read the secret file for $file_var"
    fi
    unset "$file_var"
done
unset file_var name secret_file value

# --- umask ---------------------------------------------------------------
UMASK="${UMASK:-022}"
case "$UMASK" in
    *[!0-7]* | '')
        log "ignoring invalid UMASK '$UMASK', using 022"
        UMASK=022
        ;;
esac
umask "$UMASK"

# --- time zone -------------------------------------------------------------
# musl and the Sonarr binary read TZ directly; /etc/localtime is set as well
# (when we can) for anything that looks there instead.
TZ="${TZ:-Etc/UTC}"
export TZ
if [ "$(id -u)" = "0" ]; then
    if [ -f "/usr/share/zoneinfo/$TZ" ]; then
        # Best effort: with --read-only the root file system cannot change.
        { ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime \
            && printf '%s\n' "$TZ" > /etc/timezone; } 2>/dev/null || true
    else
        log "unknown time zone '$TZ'"
    fi
fi

# --- not root: run as the given user ----------------------------------------
if [ "$(id -u)" != "0" ]; then
    if [ ! -w "$CONFIG_DIR" ]; then
        log "warning: $CONFIG_DIR is not writable by uid $(id -u); Sonarr will fail to save its configuration"
    fi
    exec "$@"
fi

# --- root: remap abc to PUID/PGID, fix ownership, drop privileges -----------
mkdir -p "$CONFIG_DIR"

# Without PUID / PGID, keep running as whoever already owns /config, so data
# from another image's default user (linuxserver's is 911:911, hotio's
# 1000:1000) is not re-owned and its media folders stay writable. A new,
# root-owned /config gets 1000:1000.
config_uid="$(stat -c '%u' "$CONFIG_DIR")"
config_gid="$(stat -c '%g' "$CONFIG_DIR")"
if [ -z "${PUID:-}" ]; then
    if [ "$config_uid" != "0" ]; then
        PUID="$config_uid"
        log "PUID not set, using the owner of $CONFIG_DIR ($PUID)"
    else
        PUID=1000
    fi
fi
if [ -z "${PGID:-}" ]; then
    if [ "$config_gid" != "0" ]; then
        PGID="$config_gid"
        log "PGID not set, using the group of $CONFIG_DIR ($PGID)"
    else
        PGID=1000
    fi
fi
if ! is_uint "$PUID"; then
    log "invalid PUID '$PUID', using 1000"
    PUID=1000
fi
if ! is_uint "$PGID"; then
    log "invalid PGID '$PGID', using 1000"
    PGID=1000
fi

# Remap `abc` so the process has a user name and home. With --read-only,
# /etc/passwd cannot change; the numeric ids are used directly then.
run_as=abc
if [ "$(id -g abc)" != "$PGID" ] && ! groupmod -o -g "$PGID" abc 2>/dev/null; then
    run_as="$PUID:$PGID"
fi
if [ "$(id -u abc)" != "$PUID" ] && ! usermod -o -u "$PUID" abc 2>/dev/null; then
    run_as="$PUID:$PGID"
fi

# Only touch ownership when it is wrong. If the top of /config is owned by
# someone else (e.g. data from an image with a different PUID), fix the whole
# tree once; otherwise only fix the files directly in it (config.xml,
# sonarr.db, logs.db, ...), which is cheap.
if [ "$(stat -c '%u:%g' "$CONFIG_DIR")" != "$PUID:$PGID" ]; then
    log "changing ownership of $CONFIG_DIR to $PUID:$PGID"
    chown -R -h "$PUID:$PGID" "$CONFIG_DIR" || log "warning: could not change ownership of $CONFIG_DIR"
else
    find "$CONFIG_DIR" -mindepth 1 -maxdepth 1 \( ! -user "$PUID" -o ! -group "$PGID" \) \
        -exec chown -h "$PUID:$PGID" {} + 2>/dev/null \
        || log "warning: could not change ownership of some files in $CONFIG_DIR"
fi

log "starting as uid $PUID, gid $PGID, umask $UMASK, TZ $TZ"
exec su-exec "$run_as" "$@"
