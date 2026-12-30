#!/bin/sh
# Every fake program of the tests is a link to this file; its own text is beside it, in "$0.body" (fake_program.rs).
[ -f "$0.body" ] || exit 127

# wait_until -e FILE | ! -e FILE: gives up after two minutes, so that nothing goes on after a test that was killed.
wait_until() {
  waited=0
  until [ "$@" ]; do
    waited=$((waited + 1))
    [ "$waited" -lt 2400 ] || exit 124
    /bin/sleep 0.05
  done
}

IFS= read -r interpreter < "$0.body"
case "$interpreter" in
  '#!/bin/sh'*) . "$0.body" ;;
  '#!'*) exec ${interpreter#??} "$0.body" "$@" ;;
  *) echo "$0.body starts with no #! line" >&2; exit 126 ;;
esac
