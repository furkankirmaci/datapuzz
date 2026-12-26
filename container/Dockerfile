# An agent that sees one folder and one web address. Put your own agent in place of Claude Code.
FROM node:24-trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends git python3 ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* && npm install -g @anthropic-ai/claude-code
USER node
WORKDIR /work
