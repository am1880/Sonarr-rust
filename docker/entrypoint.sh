#!/bin/sh
# Container entrypoint, compatible with the linuxserver/sonarr and hotio/sonarr
# images:
#
#   PUID / PGID  uid / gid to run as (default 1000 / 1000)
#   UMASK        umask for files Sonarr creates (default 022)
#   TZ           time zone, e.g. Europe/London (default Etc/UTC)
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
        ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
        printf '%s\n' "$TZ" > /etc/timezone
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
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"
if ! is_uint "$PUID"; then
    log "invalid PUID '$PUID', using 1000"
    PUID=1000
fi
if ! is_uint "$PGID"; then
    log "invalid PGID '$PGID', using 1000"
    PGID=1000
fi

if [ "$(id -g abc)" != "$PGID" ]; then
    groupmod -o -g "$PGID" abc
fi
if [ "$(id -u abc)" != "$PUID" ]; then
    usermod -o -u "$PUID" abc
fi

mkdir -p "$CONFIG_DIR"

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
exec su-exec abc "$@"
