#!/usr/bin/env bash
# End-to-end check of the worker: a real server, a real worker and the netflix_test database.
# Seeds the 7 cleaning tasks plus one job that can't work (no such task), and checks that the 7 good ones
# end up in done/, the bad one is NOT confirmed and ends up in dead/ after 3 takes (D67), and the clean table is full.
# Run from the project root:  ./scripts/worker.sh      (about 25 seconds: the bad job waits out 3 time limits of 7 s)

export DATABASE_URL="dbname=netflix_test"
PY=.venv/bin/python

cargo build --quiet || exit 1
SERVER=$(pwd)/target/debug/job_queue
WORKDIR=$(mktemp -d)
(cd "$WORKDIR" && exec "$SERVER" > server.out 2>&1) &
SERVER_PID=$!
WORKER_PID=
trap 'kill $WORKER_PID $SERVER_PID 2>/dev/null; rm -rf "$WORKDIR"' EXIT
sleep 0.5

passed=0
failed=0
check() {   # check "what" "expected" "got"
    if [ "$2" == "$3" ]; then
        passed=$((passed + 1)); echo "  ok    $1  ->  $3"
    else
        failed=$((failed + 1)); echo "  FAIL  $1  ->  '$3'   (expected '$2')"
    fi
}

$PY worker/load_raw.py > /dev/null || exit 1
psql -q -d netflix_test -c "TRUNCATE titles, title_genres" || exit 1
$PY worker/enqueue.py > /dev/null && $PY worker/enqueue.py no_such_task > /dev/null || { echo "could not seed the queue"; exit 1; }

$PY worker/worker.py > "$WORKDIR/worker.out" 2>&1 &
WORKER_PID=$!

echo "waiting for the bad job to use up its 3 tries (up to 40 s)..."
for _ in $(seq 40); do
    [ -n "$(ls "$WORKDIR"/logs/queue/dead 2>/dev/null)" ] && break
    sleep 1
done
kill -TERM $WORKER_PID; wait $WORKER_PID 2>/dev/null

count() { ls "$WORKDIR/logs/queue/$1" 2>/dev/null | wc -l | tr -d ' '; }
check "jobs in done/"                         7 "$(count done)"
check "jobs in dead/"                         1 "$(count dead)"
check "jobs still waiting or taken"           0 "$(( $(count waiting) + $(count taken) ))"
check "FAILED lines in the worker's output"   3 "$(grep -c FAILED "$WORKDIR/worker.out")"
check "DONE lines in the worker's output"     7 "$(grep -c DONE "$WORKDIR/worker.out")"
check "rows in titles"                       50 "$(psql -At -d netflix_test -c 'SELECT count(*) FROM titles')"
check "titles with a country"                50 "$(psql -At -d netflix_test -c 'SELECT count(*) FROM titles WHERE country IS NOT NULL')"
check "genre rows exist (split_genres ran)"   t "$(psql -At -d netflix_test -c 'SELECT count(*) > 0 FROM title_genres')"

echo
echo "passed $passed, failed $failed"
[ "$failed" -eq 0 ]
