FROM alpine:3
RUN apk upgrade --no-cache && apk add --no-cache tinyproxy
COPY tinyproxy.conf allowed-hosts /etc/tinyproxy/
USER tinyproxy
CMD ["tinyproxy", "-d", "-c", "/etc/tinyproxy/tinyproxy.conf"]
