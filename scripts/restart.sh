#!/usr/bin/env bash
# End-to-end restart check: kills the real server with `kill -9` (no chance to save on the
# way out) and starts it again in the same folder, then checks that nothing was lost (D17, D19).
# Run from the project root:  ./scripts/restart.sh      (takes about 3 seconds)

HOST=127.0.0.1
PORT=4747

cargo build --quiet || exit 1
SERVER=$(pwd)/target/debug/job_queue
# The server keeps jobs.log in the folder it starts in: use a fresh folder so this script
# begins with an empty queue and never touches a real jobs.log.
WORKDIR=$(mktemp -d)
SERVER_PID=""
trap '[ -n "$SERVER_PID" ] && kill $SERVER_PID 2>/dev/null; rm -rf "$WORKDIR"' EXIT

passed=0
failed=0

start_server() {
    (cd "$WORKDIR" && exec "$SERVER" 2>>"$WORKDIR/server.err") &
    SERVER_PID=$!
    sleep 0.5
    exec 3<>/dev/tcp/$HOST/$PORT
}

# kill -9 cannot be caught: the server gets no chance to tidy up, like a crash or a power cut
kill_server() {
    exec 3<&- 3>&-
    kill -9 $SERVER_PID
    { wait $SERVER_PID; } 2>/dev/null   # the braces hide bash's own "Killed" message
}

ask() {
    printf '%s\n' "$1" >&3
    read -r -t 2 reply <&3
}

check() {
    ask "$1"
    if [ "$reply" == "$2" ]; then
        passed=$((passed + 1))
        echo "  ok    $1  ->  $reply"
    else
        failed=$((failed + 1))
        echo "  FAIL  $1  ->  '$reply'   (expected '$2')"
    fi
}

# check_true "what we are checking" <command that succeeds when it is true>
check_true() {
    local what=$1
    shift
    if "$@"; then
        passed=$((passed + 1))
        echo "  ok    $what"
    else
        failed=$((failed + 1))
        echo "  FAIL  $what"
    fi
}

log_has_no_half_line() { ! grep -q 'half' "$WORKDIR/jobs.log"; }
log_ends_with_newline() { [ -z "$(tail -c 1 "$WORKDIR/jobs.log")" ]; }

echo "before the kill"
start_server
check "add resize cat.png" "ok 1"
check "add send email to bob" "ok 2"
check "add build report" "ok 3"
check "take" "job 1 resize cat.png"
check "confirm 1" "confirmed!"
check "take" "job 2 send email to bob"      # taken, never confirmed
kill_server

echo "after the first kill -9"
start_server
check "take" "job 3 build report"           # job 1 is done, job 2 is still taken: 3 is next
check "confirm 1" "error, reason: that job is not taken"   # confirmed before the kill: stays confirmed
check "confirm 2" "confirmed!"              # still taken after the restart, with a fresh time limit
check "add write tests" "ok 4"              # IDs keep going up: 1 is not handed out again
kill_server

echo "a kill in the middle of writing a line"
printf 'add 9 half-written' >> "$WORKDIR/jobs.log"   # what a kill during a write leaves behind
start_server
check "take" "job 4 write tests"            # job 9 never existed: its client got no reply
check "add after the cut" "ok 5"            # the next ID is not 10
check_true "the half line is gone from jobs.log" log_has_no_half_line
check_true "jobs.log still ends with a newline" log_ends_with_newline
kill_server

echo "a damaged log is refused"
printf 'bogus line\nadd 6 whatever\n' >> "$WORKDIR/jobs.log"
(cd "$WORKDIR" && "$SERVER" 2>"$WORKDIR/refuse.err")
status=$?
check_true "the server exits with code 1 instead of starting" [ "$status" -eq 1 ]
check_true "and says why" grep -q 'not starting' "$WORKDIR/refuse.err"

echo
echo "passed: $passed   failed: $failed"
[ "$failed" -eq 0 ]
