#!/usr/bin/env bash
# Install the fixture into a disposable directory. No system sshd, user account,
# ssh-agent, host configuration, or real SSH credentials are used.
set -eu
cd "$(dirname "$0")/.."
deps="$(mktemp -d)"
trap 'rm -rf -- "$deps"' EXIT
python3 -m pip install --disable-pip-version-check --quiet --only-binary=:all: --target "$deps" asyncssh==2.25.0 bcrypt==5.0.0
PYTHONPATH="$deps" python3 test/ssh_fixture.py
PYTHONPATH="$deps" python3 test/routes_fixture.py
