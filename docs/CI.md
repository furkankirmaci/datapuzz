# Pipelines, Kubernetes and OpenShift

datapuzz can stop a change that an agent did not explain before it reaches the main branch, and so before it reaches a
cluster. For GitHub there is an [action](../README.md#github-actions). For everything else there is an image.

- [The image](#the-image)
- [Examples](#examples)
- [Make it count](#make-it-count)
- [Infrastructure as evidence](#infrastructure-as-evidence)
- [If it fails](#if-it-fails)

## The image

`ghcr.io/furkankirmaci/datapuzz:0.2.19` has the program, git and a shell, for x86-64 and ARM. It needs no root, no
network and no writable system, and runs under any user. So it fits the OpenShift class `restricted-v2`.

```
docker run --rm -v "$PWD:/work" ghcr.io/furkankirmaci/datapuzz:0.2.19 datapuzz check
```

In a pipeline, use `datapuzz-ci` with the branch that the change goes to. Options of `datapuzz check` can follow:

```
datapuzz-ci main --report datapuzz-report.md
```

It runs `datapuzz check --strict` and compares with the commit where the change and `main` parted. So what others did in
`main` since then does not count. The exit code is 0 if all is well, 1 if the check found something, and 2 if it could
not compare.

To prove the work, add `--prove`. It runs the commands that agents wrote as [proofs](REFERENCE.md#prove-that-the-work-is-right),
so give that job no secrets, or set a [container](REFERENCE.md#prove-that-the-work-is-right) for them.

To let only finished work through, add `--complete`. The check then fails too if a goal has no result, if an objection or
a question is open, or if a test was not run.

The image has no compilers or test tools. To run tests that pieces name, put the program into your own image:

```dockerfile
FROM python:3.13-slim
RUN apt-get update && apt-get install -y --no-install-recommends git && git config --system --add safe.directory '*'
COPY --from=ghcr.io/furkankirmaci/datapuzz:0.2.19 /usr/local/bin/datapuzz /usr/local/bin/datapuzz-ci /usr/local/bin/
```

## Examples

| System | File |
|---|---|
| GitLab CI | [gitlab-ci.yml](../examples/ci/gitlab-ci.yml) |
| Jenkins | [Jenkinsfile](../examples/ci/Jenkinsfile) |
| Azure Pipelines | [azure-pipelines.yml](../examples/ci/azure-pipelines.yml) |
| Tekton, OpenShift Pipelines | [tekton.yaml](../examples/ci/tekton.yaml) |

Each needs a clone with the whole history and the target branch. The examples take care of that where the system lets
them, and say what to set where it does not.

## Make it count

- **Require the check** for the main branch. Otherwise a change can be merged although it failed.
- **Protect the pipeline file.** Let a person approve changes to it, and to `datapuzz.json`.
- **Require that branches are up to date.** The rules in `datapuzz.json` are taken from the commit where the branch
  started, so an old branch still has the old rules.
- **Let changes reach the cluster only through git**, with Argo CD or Flux on the protected branch. Agents then need no
  more than read access to the cluster. datapuzz does not see what somebody does with `kubectl` or `oc`.

Start with a check that is not required. When agents and people are used to it, make it required.

## Infrastructure as evidence

A quote must be in a file. To quote what a command printed, save it first, and name the file in the piece:

```
mkdir -p evidence
oc get deployment web -o yaml > evidence/web-before.yaml
```

```markdown
---
by: ops_agent
intent: finding
confidence: high
---

`web` ran with one replica, so each restart was an outage. I set `replicas` in `k8s/web.yaml` to 3.
`evidence/web-before.yaml` has the state before.

## Basis
- tool evidence/web-before.yaml: "replicas: 1"
- source k8s/web.yaml: "replicas: 3"
```

**Look for secrets before you save.** What gets into git stays there. Never save objects of the kind `Secret`, and look
at environment variables, logs and Terraform plans, which often contain passwords. datapuzz does not find them.

## If it fails

| Message | What to do |
|---|---|
| `no new piece names this new or changed file` | The author of the change explains the file in a piece |
| `there is no branch main in this clone` | Let the pipeline fetch the target branch too. For Jenkins, see the top of the [Jenkinsfile](../examples/ci/Jenkinsfile) |
| `cannot find where this change and main parted` | Turn off the shallow clone, for example with `GIT_DEPTH: "0"` |
