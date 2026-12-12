#!/bin/sh
set -eu
timeout 120 sh -c 'until pg_isready -h postgres -U postgres; do sleep 1; done'
