#!/usr/bin/env bash
# End-to-end check: starts a fresh server, talks to it over TCP like a real client, compares every reply.
# Run from the project root:  ./scripts/try.sh      (takes about 24 seconds: it waits for the 7 s time limit)

HOST=127.0.0.1
PORT=4747
TIME_LIMIT=7   # seconds, same as TIME_LIMIT in src/queue.rs

cargo build --quiet || exit 1
SERVER=$(pwd)/target/debug/job_queue
# The server replays jobs.log from the folder it starts in, so start it in an empty one:
# the script must begin with an empty queue, and must not touch a real jobs.log.
WORKDIR=$(mktemp -d)
(cd "$WORKDIR" && exec "$SERVER") &
SERVER_PID=$!
trap 'kill $SERVER_PID 2>/dev/null; rm -rf "$WORKDIR"' EXIT   # stop the server we started, whatever happens
sleep 0.5

passed=0
failed=0

# open a client connection on file descriptor 3
connect() { exec 3<>/dev/tcp/$HOST/$PORT; }
disconnect() { exec 3<&- 3>&-; }

# send one line, read one reply line (give up after 2 s)
ask() {
    printf '%s\n' "$1" >&3
    read -r -t 2 reply <&3
}

# check "what we send" "what we expect back"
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

echo "basic flow"
connect
check "add send email" "ok 1"
check "add resize image" "ok 2"
check "take" "job 1 send email"
check "confirm 1" "confirmed!"
check "confirm 1" "error, reason: that job is not taken"
check "confirm 99" "error, reason: that job is not taken"

echo "bad input (connection must stay open)"
check "" "error, reason: Empty command!"
check "add" "error, reason: Invalid payload!"
check "take 3" "error, reason: take does NOT take any arguments!"
check "confirm abc" "error, reason: confirm needs an ID!"
check "TAKE" "error, reason: Invalid or unknown command!"
check "take" "job 2 resize image"
check "confirm 2" "confirmed!"
check "take" "empty"
disconnect

echo "a half-sent line is never run (D16)"
connect
printf 'add ghost' >&3        # no newline, then the client vanishes
disconnect
connect
check "take" "empty"          # still empty: "ghost" was never added
disconnect

echo "queue survives a client leaving; IDs keep going up"
connect
check "add later" "ok 3"
disconnect
connect
check "take" "job 3 later"
echo "  (waiting ${TIME_LIMIT}s without confirming job 3...)"
sleep $((TIME_LIMIT + 1))
check "confirm 3" "error, reason: that job is expired and is waiting"   # too late: back in waiting
check "take" "job 3 later"    # time limit passed: back in waiting, handed out again (tries = 2)
sleep $((TIME_LIMIT + 1))
check "take" "job 3 later"    # tries = 3
sleep $((TIME_LIMIT + 1))
check "take" "empty"          # after 3 tries it is set aside (D5), not handed out again
disconnect

echo
echo "passed: $passed   failed: $failed"
[ "$failed" -eq 0 ]
