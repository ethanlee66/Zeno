#!/bin/sh
set -u
old_pid=$1
staged=$2
target=$3
work=${0%/*}
case "$work" in */zeno-update-??????) ;; *) exit 1 ;; esac
scratch=

log() {
  echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') $*"
}

cleanup() {
  rm -rf "$work"
  # A failed restore or an unconfirmed launch must leave the backup intact.
  if [ -n "$scratch" ] && [ ! -e "$scratch/previous" ]; then
    rm -rf "$scratch"
  fi
}
trap cleanup EXIT

reopen_previous() {
  log "$1; reopening previous version"
  open "$target" || log "could not reopen previous version"
  exit 1
}

log "waiting for process $old_pid"
i=0
while kill -0 "$old_pid" 2>/dev/null; do
  if [ "$i" -ge 100 ]; then
    log "timed out waiting for exit; cancelling update"
    exit 1
  fi
  sleep 0.2
  i=$((i + 1))
done

# Keep both renames on the install volume, even when TMPDIR is elsewhere.
scratch=$(mktemp -d "${target%/*}/.zeno-update.XXXXXX") || reopen_previous "cannot stage update"
new="$scratch/new.app"
backup="$scratch/previous"
ditto "$staged" "$new" || reopen_previous "copy failed"
codesign --verify --deep --strict "$new" || reopen_previous "signature verification failed"
mv "$target" "$backup" || reopen_previous "backup failed"

if mv "$new" "$target"; then
  # open -W exits on launch failure or when the new instance exits. The
  # separate ready signal distinguishes a completed bootstrap from a crash.
  open -n -W "$target" --args "--zeno-update=${scratch##*/}" &
  waiter=$!
  i=0
  while [ ! -f "$scratch/ready" ] && kill -0 "$waiter" 2>/dev/null && [ "$i" -lt 300 ]; do
    sleep 0.2
    i=$((i + 1))
  done
  if kill -0 "$waiter" 2>/dev/null; then
    # Stop only the open -W waiter. The app may still be starting.
    kill "$waiter" 2>/dev/null
    wait "$waiter" 2>/dev/null
    if [ ! -f "$scratch/ready" ]; then
      log "startup unconfirmed; keeping backup at $backup"
      exit 1
    fi
  fi
  if [ -f "$scratch/ready" ]; then
    rm -rf "$backup"
    log "startup confirmed"
    exit 0
  fi
  wait "$waiter"
  log "launch ended before confirmation (status $?)"
  if ! mv "$target" "$new"; then
    log "cannot move failed update; keeping backup at $backup"
    exit 1
  fi
else
  log "replacement failed"
fi

if mv "$backup" "$target"; then
  reopen_previous "restored backup"
fi
log "restore failed; keeping backup at $backup"
exit 1
