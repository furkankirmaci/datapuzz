# An agent that sees one folder and one web address. Put your own agent in place of Claude Code.
FROM node:24-trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends git python3 ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* && npm install -g @anthropic-ai/claude-code
# For the hook that keeps the agent from finishing without a piece. Use the version that you start `datapuzz run` with.
COPY --from=ghcr.io/furkankirmaci/datapuzz:0.2.10 /usr/local/bin/datapuzz /usr/local/bin/
# The folder belongs to another user outside, and git would refuse it.
RUN git config --system --add safe.directory /work
USER node
WORKDIR /work
