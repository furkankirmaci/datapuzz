FROM alpine:3.20
RUN apk add --no-cache tinyproxy
COPY tinyproxy.conf allowed-hosts /etc/tinyproxy/
USER tinyproxy
CMD ["tinyproxy", "-d", "-c", "/etc/tinyproxy/tinyproxy.conf"]
