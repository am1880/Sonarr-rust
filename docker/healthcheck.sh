#!/bin/sh
# Docker HEALTHCHECK: GET http://<host>:<port><urlbase>/ping, and with
# EnableSsl https://<host>:<sslport><urlbase>/ping when HTTP does not answer.
#
# Port, SSL port, EnableSsl, URL base and bind address come from the
# SONARR__SERVER__* environment overrides when set, otherwise from
# /config/config.xml, otherwise defaults. (/ping is served under the URL base
# and needs no authentication. Sonarr always serves HTTP, also with SSL
# enabled, as upstream does; HTTPS is only a fallback here, without
# certificate verification since the certificate names the public host.)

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

if wget -q -T 5 -O /dev/null "http://${host}:${port}${url_base}/ping"; then
    exit 0
fi

if [ -n "${SONARR__SERVER__ENABLESSL+x}" ]; then
    enable_ssl="$SONARR__SERVER__ENABLESSL"
else
    enable_ssl="$(xml_value EnableSsl)"
fi
case "$enable_ssl" in
    [Tt][Rr][Uu][Ee]) ;;
    *) exit 1 ;;
esac

if [ -n "${SONARR__SERVER__SSLPORT+x}" ]; then
    ssl_port="$SONARR__SERVER__SSLPORT"
else
    ssl_port="$(xml_value SslPort)"
fi
case "$ssl_port" in
    '' | *[!0-9]*) ssl_port=9898 ;;
esac

exec wget -q -T 5 --no-check-certificate -O /dev/null "https://${host}:${ssl_port}${url_base}/ping"
