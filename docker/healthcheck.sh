#!/bin/sh
# Docker HEALTHCHECK: GET http://<host>:<port><urlbase>/ping.
#
# Port, URL base and bind address come from the SONARR__SERVER__* environment
# overrides when set, otherwise from /config/config.xml, otherwise defaults.
# (/ping is served under the URL base and needs no authentication.)

CONFIG_FILE=/config/config.xml

xml_value() {
    [ -r "$CONFIG_FILE" ] || return 0
    sed -n "s:.*<$1>[[:space:]]*\([^<]*\)[[:space:]]*</$1>.*:\1:p" "$CONFIG_FILE" | head -n 1
}

if [ -n "${SONARR__SERVER__PORT+x}" ]; then
    port="$SONARR__SERVER__PORT"
else
    port="$(xml_value Port)"
fi
case "$port" in
    '' | *[!0-9]*) port=8989 ;;
esac

if [ -n "${SONARR__SERVER__URLBASE+x}" ]; then
    url_base="$SONARR__SERVER__URLBASE"
else
    url_base="$(xml_value UrlBase)"
fi
url_base="$(printf '%s' "$url_base" | sed 's:^/*::; s:/*$::')"
[ -n "$url_base" ] && url_base="/$url_base"

if [ -n "${SONARR__SERVER__BINDADDRESS+x}" ]; then
    bind="$SONARR__SERVER__BINDADDRESS"
else
    bind="$(xml_value BindAddress)"
fi
case "$bind" in
    '' | '*' | 0.0.0.0 | '::' | '[::]') host=127.0.0.1 ;;
    '['*']') host="$bind" ;;
    *:*) host="[$bind]" ;;
    *) host="$bind" ;;
esac

exec wget -q -T 5 -O /dev/null "http://${host}:${port}${url_base}/ping"
